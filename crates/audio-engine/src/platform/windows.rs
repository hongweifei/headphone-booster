use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use windows::core::{Error, GUID, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDevice,
    IMMDeviceCollection, IMMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantToStringAlloc, PROPVARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};

use crate::error::{EngineError, Result};
use crate::faults::Faults;
use crate::platform::cpal_output;
use crate::platform::{
    spawn_thread, CaptureInfo, OutputInfo, PlaybackShared, ReadySender, CAPTURE_THREAD_NAME,
    PLAYBACK_THREAD_NAME,
};
use crate::ring::SpscRing;
use crate::route::{
    read_route_state, remove_route_state, write_route_state, RouteState, SavedEndpoint,
};
use crate::types::OutputDevice;

pub(crate) const BACKEND: &str = "WASAPI（VB-Cable）";

const CABLE_RENDER_MARKER: &str = "CABLE Input";
const CABLE_CAPTURE_MARKER: &str = "CABLE Output";
const VB_AUDIO_MARKER: &str = "VB-Audio Virtual Cable";
const FORBIDDEN_OUTPUT_MARKERS: &[&str] =
    &[CABLE_RENDER_MARKER, CABLE_CAPTURE_MARKER, VB_AUDIO_MARKER];
const INSTALL_HINT: &str =
    "未检测到 VB-Cable 虚拟声卡。请安装 VB-Cable 后重试：https://vb-audio.com/Cable/";

const CLSID_MMDEVICE_ENUMERATOR: GUID = GUID::from_u128(0xbcde0395_e52f_467c_8e3d_c4579291692e);
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_IPOLICYCONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

/// 每个使用 COM 的操作都必须在当前线程确保 COM 可用。
///
/// - S_OK / S_FALSE：本次调用成功（含“已按 MTA 初始化”），析构时配对 `CoUninitialize`。
/// - RPC_E_CHANGED_MODE：线程已被其他组件初始化为 STA（常见于 WebView2 主线程）。
///   COM 仍可用，析构时不能 `CoUninitialize`，否则会破坏对方的初始化计数。
/// - 其他失败：返回错误。
struct ComGuard {
    uninitialize: bool,
}

impl ComGuard {
    fn init() -> Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            return Ok(Self { uninitialize: true });
        }
        if hr == RPC_E_CHANGED_MODE {
            return Ok(Self {
                uninitialize: false,
            });
        }
        Err(EngineError::init(format!(
            "初始化 COM 失败（HRESULT 0x{:08X}）：{}。请重启应用后重试。",
            hr.0 as u32,
            Error::from_hresult(hr)
        )))
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            unsafe { CoUninitialize() };
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn pwstr_to_string(value: PWSTR) -> Result<String> {
    let text = unsafe { value.to_string() };
    unsafe { CoTaskMemFree(Some(value.0 as *const c_void)) };
    text.map_err(|err| EngineError::device(format!("音频端点字符串转换失败：{err}")))
}

fn endpoint_name(device: &IMMDevice) -> Result<String> {
    let store = unsafe { device.OpenPropertyStore(STGM_READ) }
        .map_err(|err| EngineError::device(format!("打开音频端点属性失败：{err}")))?;
    let prop = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }
        .map_err(|err| EngineError::device(format!("读取音频端点名称失败：{err}")))?;
    let value = unsafe { PropVariantToStringAlloc(&prop) }
        .map_err(|err| EngineError::device(format!("转换音频端点名称失败：{err}")))?;
    pwstr_to_string(value)
}

#[derive(Clone, Debug)]
struct Endpoint {
    id: String,
    name: String,
}

fn endpoint_of(device: &IMMDevice) -> Result<Endpoint> {
    let id = pwstr_to_string(
        unsafe { device.GetId() }
            .map_err(|err| EngineError::device(format!("读取音频端点 ID 失败：{err}")))?,
    )?;
    let name = endpoint_name(device)?;
    Ok(Endpoint { id, name })
}

fn device_enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(
            &CLSID_MMDEVICE_ENUMERATOR,
            None::<&windows::core::IUnknown>,
            CLSCTX_ALL,
        )
        .map_err(|err| EngineError::init(format!("创建音频设备枚举器失败：{err}")))?;
        Ok(enumerator)
    }
}

fn collect_endpoints(
    enumerator: &IMMDeviceEnumerator,
    data_flow: EDataFlow,
) -> Result<Vec<Endpoint>> {
    let collection: IMMDeviceCollection =
        unsafe { enumerator.EnumAudioEndpoints(data_flow, DEVICE_STATE_ACTIVE) }
            .map_err(|err| EngineError::device(format!("枚举系统音频端点失败：{err}")))?;
    let count = unsafe { collection.GetCount() }
        .map_err(|err| EngineError::device(format!("读取音频端点数量失败：{err}")))?;
    let mut endpoints = Vec::with_capacity(count as usize);
    for index in 0..count {
        let device = unsafe { collection.Item(index) }
            .map_err(|err| EngineError::device(format!("读取音频端点失败：{err}")))?;
        endpoints.push(endpoint_of(&device)?);
    }
    Ok(endpoints)
}

fn render_endpoints(enumerator: &IMMDeviceEnumerator) -> Result<Vec<Endpoint>> {
    collect_endpoints(enumerator, eRender)
}

fn capture_endpoints(enumerator: &IMMDeviceEnumerator) -> Result<Vec<Endpoint>> {
    collect_endpoints(enumerator, eCapture)
}

fn default_endpoint(enumerator: &IMMDeviceEnumerator, role: ERole) -> Result<Endpoint> {
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, role) }.map_err(|err| {
        EngineError::route(format!(
            "读取默认输出设备失败（角色 {}）：{err}",
            role_label(role.0)
        ))
    })?;
    endpoint_of(&device)
}

fn role_label(role: i32) -> &'static str {
    match role {
        0 => "eConsole",
        1 => "eMultimedia",
        2 => "eCommunications",
        _ => "未知角色",
    }
}

fn is_virtual_endpoint(name: &str) -> bool {
    FORBIDDEN_OUTPUT_MARKERS
        .iter()
        .any(|marker| name.contains(marker))
}

// ---------------------------------------------------------------------------
// IPolicyConfig：Windows 未公开 API，但被系统工具广泛用于切换默认端点。
// 这里按 IUnknown + 12 个方法的 vtable 顺序声明；只调用 SetDefaultEndpoint。
// ---------------------------------------------------------------------------

#[repr(C)]
struct IPolicyConfigVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_mix_format: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut *mut c_void) -> HRESULT,
    get_device_format:
        unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut *mut c_void) -> HRESULT,
    reset_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT,
    set_device_format:
        unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void, *mut c_void) -> HRESULT,
    get_processing_period:
        unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut i64, *mut i64) -> HRESULT,
    set_processing_period: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut i64) -> HRESULT,
    get_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void) -> HRESULT,
    set_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void) -> HRESULT,
    get_property_value: unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        *const PROPERTYKEY,
        *mut PROPVARIANT,
    ) -> HRESULT,
    set_property_value: unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        *const PROPERTYKEY,
        *const PROPVARIANT,
    ) -> HRESULT,
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
    set_endpoint_visibility: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
}

#[link(name = "ole32")]
extern "system" {
    #[link_name = "CoCreateInstance"]
    fn policy_co_create_instance(
        rclsid: *const GUID,
        punkouter: *mut c_void,
        dwclscontext: u32,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT;
}

struct PolicyConfig(*mut c_void);

impl PolicyConfig {
    fn new() -> Result<Self> {
        let mut raw: *mut c_void = null_mut();
        let hr = unsafe {
            policy_co_create_instance(
                &CLSID_POLICY_CONFIG_CLIENT,
                null_mut(),
                CLSCTX_ALL.0,
                &IID_IPOLICYCONFIG,
                &mut raw,
            )
        };
        hr.ok().map_err(|err| {
            EngineError::route(format!(
                "创建系统音频策略对象失败：{err}。请在 Windows 设置的“系统 > 声音”中手动切换默认输出。"
            ))
        })?;
        if raw.is_null() {
            return Err(EngineError::route("系统音频策略对象返回了空接口"));
        }
        Ok(Self(raw))
    }

    fn set_default_endpoint(&self, device_id: &str, role: ERole) -> Result<()> {
        let device_id = wide(device_id);
        let vtable = unsafe { *(self.0 as *const *const IPolicyConfigVtbl) };
        if vtable.is_null() {
            return Err(EngineError::route("系统音频策略对象缺少虚表"));
        }
        let hr =
            unsafe { ((*vtable).set_default_endpoint)(self.0, PCWSTR(device_id.as_ptr()), role.0) };
        hr.ok().map_err(|err| {
            EngineError::route(format!(
                "切换默认输出失败（角色 {}）：{err}",
                role_label(role.0)
            ))
        })
    }
}

impl Drop for PolicyConfig {
    fn drop(&mut self) {
        unsafe {
            let vtable = *(self.0 as *const *const IPolicyConfigVtbl);
            if !vtable.is_null() {
                ((*vtable).release)(self.0);
            }
        }
    }
}

fn restore_saved(
    enumerator: &IMMDeviceEnumerator,
    policy: &PolicyConfig,
    saved: &[SavedEndpoint],
) -> Result<()> {
    let renders = render_endpoints(enumerator)?;
    for endpoint in saved {
        let role = match endpoint.role {
            0 => eConsole,
            1 => eMultimedia,
            2 => eCommunications,
            other => {
                return Err(EngineError::RouteState(format!(
                    "路由状态文件包含无效角色 {other}"
                )))
            }
        };
        let target = renders
            .iter()
            .find(|device| device.id == endpoint.id)
            .or_else(|| renders.iter().find(|device| device.name == endpoint.name))
            .ok_or_else(|| {
                EngineError::route(format!(
                    "无法恢复系统默认输出：找不到设备「{}」（角色 {}）。请在系统设置中手动选择输出设备。",
                    endpoint.name,
                    role_label(endpoint.role as i32)
                ))
            })?;
        policy.set_default_endpoint(&target.id, role)?;
    }
    Ok(())
}

pub(crate) fn list_output_devices() -> Result<Vec<OutputDevice>> {
    let _com = ComGuard::init()?;
    let enumerator = device_enumerator()?;
    let mut result = Vec::new();
    for endpoint in render_endpoints(&enumerator)? {
        if endpoint.name.is_empty()
            || is_virtual_endpoint(&endpoint.name)
            || result
                .iter()
                .any(|device: &OutputDevice| device.name == endpoint.name)
        {
            continue;
        }
        result.push(OutputDevice {
            id: endpoint.name.clone(),
            name: endpoint.name,
        });
    }
    Ok(result)
}

pub(crate) struct Route {
    endpoints: Vec<SavedEndpoint>,
    previous_default_name: String,
    state_dir: PathBuf,
}

impl Route {
    pub(crate) fn resolved_output(&self, requested: &Option<String>) -> Option<String> {
        requested
            .clone()
            .or_else(|| Some(self.previous_default_name.clone()))
    }

    pub(crate) fn restore(self) -> Result<()> {
        let _com = ComGuard::init()?;
        let enumerator = device_enumerator()?;
        let policy = PolicyConfig::new()?;
        restore_saved(&enumerator, &policy, &self.endpoints)?;
        remove_route_state(&self.state_dir)
    }
}

pub(crate) fn prepare_route(state_dir: &Path) -> Result<Route> {
    let _com = ComGuard::init()?;
    let enumerator = device_enumerator()?;
    let renders = render_endpoints(&enumerator)?;

    let cable = renders
        .iter()
        .find(|endpoint| endpoint.name.contains(CABLE_RENDER_MARKER))
        .ok_or_else(|| EngineError::VirtualDevice(INSTALL_HINT.to_string()))?;

    let captures = capture_endpoints(&enumerator)?;
    if !captures
        .iter()
        .any(|endpoint| endpoint.name.contains(CABLE_CAPTURE_MARKER))
    {
        return Err(EngineError::VirtualDevice(INSTALL_HINT.to_string()));
    }

    let roles = [eConsole, eMultimedia, eCommunications];
    let mut saved = Vec::with_capacity(roles.len());
    for role in roles {
        let endpoint = default_endpoint(&enumerator, role)?;
        if is_virtual_endpoint(&endpoint.name) {
            return Err(EngineError::route(
                "系统默认输出已经是 VB-Cable。请先在系统设置中切回物理输出设备后再启动。",
            ));
        }
        saved.push(SavedEndpoint {
            role: role.0 as u32,
            id: endpoint.id,
            name: endpoint.name,
        });
    }

    let previous_default_name = saved
        .iter()
        .find(|endpoint| endpoint.role == eConsole.0 as u32)
        .or_else(|| saved.first())
        .map(|endpoint| endpoint.name.clone())
        .unwrap_or_default();

    let mut state = RouteState::new("windows", previous_default_name.clone());
    state.endpoints = saved.clone();
    write_route_state(state_dir, &state)?;

    let policy = match PolicyConfig::new() {
        Ok(policy) => policy,
        Err(err) => {
            // 尚未切换任何端点，删除刚写入的状态文件，避免下次启动做无意义恢复。
            let _ = remove_route_state(state_dir);
            return Err(err);
        }
    };
    for endpoint in &saved {
        if let Err(err) = policy.set_default_endpoint(&cable.id, ERole(endpoint.role as i32)) {
            let restore_error = restore_saved(&enumerator, &policy, &saved).err();
            if restore_error.is_none() {
                let _ = remove_route_state(state_dir);
            }
            return Err(match restore_error {
                Some(restore_error) => {
                    EngineError::route(format!("{err}；同时恢复系统默认输出失败：{restore_error}"))
                }
                None => err,
            });
        }
    }

    Ok(Route {
        endpoints: saved,
        previous_default_name,
        state_dir: state_dir.to_path_buf(),
    })
}

pub(crate) fn recover_stale_route(state_dir: &Path) -> Result<()> {
    let _com = ComGuard::init()?;
    let Some(state) = read_route_state(state_dir)? else {
        return Ok(());
    };
    if state.platform != "windows" {
        remove_route_state(state_dir)?;
        return Ok(());
    }

    let mut roles: Vec<u32> = state
        .endpoints
        .iter()
        .map(|endpoint| endpoint.role)
        .collect();
    roles.sort_unstable();
    if roles != [0u32, 1, 2] {
        return Err(EngineError::RouteState(
            "路由状态文件缺少完整的三个默认输出端点，无法恢复。请在系统设置中手动选择输出设备。"
                .to_string(),
        ));
    }

    let enumerator = device_enumerator()?;
    let policy = PolicyConfig::new()?;
    restore_saved(&enumerator, &policy, &state.endpoints)?;
    remove_route_state(state_dir)
}

pub(crate) fn spawn_capture(
    faults: Arc<Faults>,
    ready: ReadySender<CaptureInfo>,
) -> JoinHandle<()> {
    spawn_thread(CAPTURE_THREAD_NAME, move || match build_capture(&faults) {
        Ok((info, stream)) => {
            if ready.send(Ok(info)).is_err() {
                return;
            }
            while !faults.stop_requested() {
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(stream);
        }
        Err(err) => {
            let _ = ready.send(Err(err));
        }
    })
}

fn input_error_callback(faults: Arc<Faults>) -> impl FnMut(cpal::Error) + Send + 'static {
    move |err: cpal::Error| {
        let code = cpal_output::fault_code(&err);
        if code != 0 {
            faults.report_capture_code(code);
        }
    }
}

fn build_capture(faults: &Arc<Faults>) -> Result<(CaptureInfo, cpal::Stream)> {
    let host = cpal::default_host();
    let device = host
        .input_devices()
        .map_err(|err| EngineError::device(format!("无法枚举输入设备：{err}")))?
        .find(|device| {
            device
                .description()
                .map(|description| description.name().contains(CABLE_CAPTURE_MARKER))
                .unwrap_or(false)
        })
        .ok_or_else(|| EngineError::VirtualDevice(INSTALL_HINT.to_string()))?;

    let supported = device.default_input_config().map_err(|err| {
        EngineError::device(format!("无法读取 {CABLE_CAPTURE_MARKER} 的采集格式：{err}"))
    })?;
    let channels = supported.channels();
    let sample_rate = supported.sample_rate();
    let format = supported.sample_format();
    if channels == 0 {
        return Err(EngineError::device("VB-Cable 采集设备声道数为 0"));
    }

    let ring = Arc::new(SpscRing::new((sample_rate as usize / 2).max(2048)));
    let channel_count = channels as usize;
    let config = supported.config();

    let stream = match format {
        SampleFormat::F32 => {
            let callback_ring = Arc::clone(&ring);
            device.build_input_stream::<f32, _, _>(
                config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    push_f32(&callback_ring, data, channel_count);
                },
                input_error_callback(Arc::clone(faults)),
                None,
            )
        }
        SampleFormat::I16 => {
            let callback_ring = Arc::clone(&ring);
            device.build_input_stream::<i16, _, _>(
                config,
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    push_i16(&callback_ring, data, channel_count);
                },
                input_error_callback(Arc::clone(faults)),
                None,
            )
        }
        SampleFormat::U16 => {
            let callback_ring = Arc::clone(&ring);
            device.build_input_stream::<u16, _, _>(
                config,
                move |data: &[u16], _: &cpal::InputCallbackInfo| {
                    push_u16(&callback_ring, data, channel_count);
                },
                input_error_callback(Arc::clone(faults)),
                None,
            )
        }
        other => {
            return Err(EngineError::device(format!(
                "VB-Cable 采集格式 {other:?} 不受支持（支持 float32 / int16 / uint16）"
            )))
        }
    }
    .map_err(|err| EngineError::device(format!("创建 {CABLE_CAPTURE_MARKER} 采集流失败：{err}")))?;

    stream
        .play()
        .map_err(|err| EngineError::device(format!("启动 VB-Cable 采集流失败：{err}")))?;

    Ok((
        CaptureInfo {
            ring,
            sample_rate,
            channels,
            label: "VB-Cable 系统采集".to_string(),
        },
        stream,
    ))
}

#[inline]
fn push_f32(ring: &SpscRing, data: &[f32], channels: usize) {
    if channels == 2 {
        ring.push_interleaved(data);
        return;
    }
    push_converted(ring, data.len() / channels, |index| {
        let base = index * channels;
        let left = data[base];
        let right = if channels > 1 { data[base + 1] } else { left };
        (left, right)
    });
}

#[inline]
fn push_i16(ring: &SpscRing, data: &[i16], channels: usize) {
    push_converted(ring, data.len() / channels, |index| {
        let base = index * channels;
        let left = data[base] as f32 / 32768.0;
        let right = if channels > 1 {
            data[base + 1] as f32 / 32768.0
        } else {
            left
        };
        (left, right)
    });
}

#[inline]
fn push_u16(ring: &SpscRing, data: &[u16], channels: usize) {
    push_converted(ring, data.len() / channels, |index| {
        let base = index * channels;
        let left = (data[base] as f32 - 32768.0) / 32768.0;
        let right = if channels > 1 {
            (data[base + 1] as f32 - 32768.0) / 32768.0
        } else {
            left
        };
        (left, right)
    });
}

#[inline]
fn push_converted(ring: &SpscRing, frames: usize, mut frame: impl FnMut(usize) -> (f32, f32)) {
    let mut block = [0.0f32; 1024];
    let mut processed = 0;
    while processed < frames {
        let count = (frames - processed).min(block.len() / 2);
        for i in 0..count {
            let (left, right) = frame(processed + i);
            block[i * 2] = left;
            block[i * 2 + 1] = right;
        }
        ring.push_interleaved(&block[..count * 2]);
        processed += count;
    }
}

pub(crate) fn spawn_playback(
    shared: PlaybackShared,
    output: Option<String>,
    ready: ReadySender<OutputInfo>,
) -> JoinHandle<()> {
    spawn_thread(PLAYBACK_THREAD_NAME, move || {
        let _com = match ComGuard::init() {
            Ok(guard) => guard,
            Err(err) => {
                let _ = ready.send(Err(err));
                return;
            }
        };
        cpal_output::run(shared, output, FORBIDDEN_OUTPUT_MARKERS, ready);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;

    struct StaGuard;

    impl Drop for StaGuard {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    #[test]
    fn list_output_devices_succeeds_on_sta_thread() {
        let devices = std::thread::spawn(|| {
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            assert!(hr.is_ok(), "STA 初始化失败：0x{:08X}", hr.0 as u32);
            let _guard = StaGuard;
            list_output_devices()
        })
        .join()
        .expect("STA 测试线程崩溃");

        let devices = devices.expect("STA 线程枚举输出设备失败");
        assert!(!devices.is_empty(), "STA 线程未枚举到任何物理输出设备");
    }
}
