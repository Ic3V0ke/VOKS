use crate::phone::{PhoneCommand, PhoneController};
use crate::profile::Library;
use serde::{Deserialize, Serialize};
use std::mem::size_of;
use std::ptr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{window::Monitor, AppHandle, Emitter, Manager, WebviewWindow};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMSBT_NONE, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND,
};
use windows_sys::Win32::Graphics::Gdi::{
    CombineRgn, CreatePolygonRgn, CreateRectRgn, DeleteObject, EnumDisplayDevicesW, SetWindowRgn,
    DISPLAY_DEVICEW, RGN_DIFF, RGN_OR, WINDING,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    SystemParametersInfoW, EDD_GET_DEVICE_INTERFACE_NAME, GWL_EXSTYLE, HWND_TOPMOST,
    SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SW_HIDE, SW_SHOWNOACTIVATE,
    WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

const CHANGED: &str = "voks-incoming";
const LABEL: &str = "incoming";
const WIDTH: f64 = 460.0;
const HEIGHT: f64 = 272.0;
const TRAY: f64 = 37.0;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Caller {
    pub call_id: String,
    pub name: Option<String>,
    pub number: Option<String>,
    pub hidden_number: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    #[default]
    Hidden,
    Ringing,
    Retracting,
    Accepted,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    revision: u64,
    ticket: u64,
    phase: Phase,
    caller: Option<Caller>,
    preview: bool,
    animated: bool,
    speed: u16,
    bottom_shift: f64,
}

#[derive(Default)]
struct State {
    scene: Scene,
    observed: Option<Caller>,
    active: Option<ActiveCall>,
    suppressed: Option<String>,
    pending: bool,
}

#[derive(Default)]
pub struct Runtime(Mutex<State>);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CallPresence {
    Waiting,
    Connected,
    Offline,
    Ended,
}

struct ActiveCall {
    caller: Caller,
    presence: CallPresence,
    deadline: Option<Instant>,
}

impl ActiveCall {
    fn set_presence(&mut self, presence: CallPresence, now: Instant) {
        self.presence = presence;
        self.deadline = match presence {
            CallPresence::Waiting => Some(now + Duration::from_secs(12)),
            CallPresence::Offline => Some(now + Duration::from_secs(35)),
            CallPresence::Connected | CallPresence::Ended => None,
        };
    }
}

enum Change {
    Show(Caller, Phase),
    Refresh(Scene),
    Retract(Scene),
}

impl State {
    fn update(&mut self, phase: Phase) -> Scene {
        self.scene.phase = phase;
        self.scene.revision += 1;
        self.scene.clone()
    }

    fn start(
        &mut self,
        caller: Option<Caller>,
        preview: bool,
        animated: bool,
        speed: u16,
        shift: f64,
        phase: Phase,
    ) -> Scene {
        self.scene.ticket += 1;
        self.scene.caller = caller;
        self.scene.preview = preview;
        self.scene.animated = animated;
        self.scene.speed = speed;
        self.scene.bottom_shift = shift;
        self.pending = false;
        self.update(phase)
    }

    fn decide(&mut self, decision: Decision) -> Scene {
        self.pending = false;
        if let Some(caller) = &self.scene.caller {
            self.suppressed = Some(caller.call_id.clone());
            if decision == Decision::Accept {
                let mut active = ActiveCall {
                    caller: caller.clone(),
                    presence: CallPresence::Waiting,
                    deadline: None,
                };
                active.set_presence(CallPresence::Waiting, Instant::now());
                self.active = Some(active);
            }
        }
        self.update(if decision == Decision::Accept {
            Phase::Accepted
        } else {
            Phase::Retracting
        })
    }

    fn finish(&mut self, ticket: u64) -> Option<Scene> {
        if self.scene.ticket != ticket || self.scene.phase != Phase::Retracting {
            return None;
        }
        self.scene.caller = None;
        self.scene.preview = false;
        Some(self.update(Phase::Hidden))
    }

    fn reconcile(&mut self, now: Instant) -> Option<Change> {
        if self.active.as_ref().is_some_and(|active| {
            active.presence == CallPresence::Ended || active.deadline.is_some_and(|end| now >= end)
        }) {
            let active = self.active.take().unwrap();
            if self.scene.phase == Phase::Accepted
                && self
                    .scene
                    .caller
                    .as_ref()
                    .is_some_and(|caller| caller.call_id == active.caller.call_id)
            {
                return Some(Change::Retract(self.update(Phase::Retracting)));
            }
        }
        if self.pending {
            return None;
        }
        if let Some(ringing) = self
            .observed
            .as_ref()
            .filter(|caller| self.suppressed.as_deref() != Some(&caller.call_id))
        {
            if self.scene.phase == Phase::Ringing
                && self
                    .scene
                    .caller
                    .as_ref()
                    .is_some_and(|caller| caller.call_id == ringing.call_id)
            {
                if self.scene.caller.as_ref() == Some(ringing) {
                    return None;
                }
                self.scene.caller = Some(ringing.clone());
                return Some(Change::Refresh(self.update(Phase::Ringing)));
            }
            return Some(Change::Show(ringing.clone(), Phase::Ringing));
        }
        if self.scene.phase == Phase::Ringing && !self.scene.preview {
            return Some(Change::Retract(self.update(Phase::Retracting)));
        }
        if self.scene.phase == Phase::Hidden {
            return self
                .active
                .as_ref()
                .map(|active| Change::Show(active.caller.clone(), Phase::Accepted));
        }
        None
    }
}

fn incoming_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(LABEL)
}

fn emit(app: &AppHandle, scene: &Scene) {
    let _ = app.emit_to(LABEL, CHANGED, scene);
}

fn on_ui(app: &AppHandle, action: impl FnOnce(&AppHandle) + Send + 'static) {
    let app = app.clone();
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || action(&handle));
}

pub fn prepare(app: &AppHandle) {
    if let Some(window) = incoming_window(app) {
        if let Ok(hwnd) = window.hwnd() {
            empty_region(hwnd.0);
            unsafe {
                let style = GetWindowLongPtrW(hwnd.0, GWL_EXSTYLE);
                let tool = (style & !(WS_EX_APPWINDOW as isize)) | WS_EX_TOOLWINDOW as isize;
                SetWindowLongPtrW(hwnd.0, GWL_EXSTYLE, tool);
            }
            set_dwm(hwnd.0, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
            // Desktop Acrylic can paint the full rectangle outside the shaped glass card.
            set_dwm(hwnd.0, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE);
        }
    }
}

pub fn observe(
    app: &AppHandle,
    caller: Option<Caller>,
    presence_of: impl FnOnce(&str) -> CallPresence,
) {
    let runtime = app.state::<Runtime>();
    let mut state = runtime.0.lock().unwrap();
    let mut changed = state.observed != caller;
    state.observed = caller;
    let mut deadline = None;
    if let Some(active) = &mut state.active {
        let presence = presence_of(&active.caller.call_id);
        if presence != active.presence {
            active.set_presence(presence, Instant::now());
            deadline = active.deadline;
            changed = true;
        }
    }
    drop(state);
    if changed {
        on_ui(app, sync_observed);
    }
    if let Some(deadline) = deadline {
        reconcile_at(app, deadline);
    }
}

fn sync_observed(app: &AppHandle) {
    let next = app
        .state::<Runtime>()
        .0
        .lock()
        .unwrap()
        .reconcile(Instant::now());
    match next {
        Some(Change::Show(caller, phase)) => {
            let _ = start(app, Some(caller), false, phase);
        }
        Some(Change::Refresh(scene)) => emit(app, &scene),
        Some(Change::Retract(scene)) => start_exit(app, scene),
        None => {}
    }
}

fn reconcile_at(app: &AppHandle, deadline: Instant) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(deadline.saturating_duration_since(Instant::now())).await;
        on_ui(&app, sync_observed);
    });
}

fn start(
    app: &AppHandle,
    caller: Option<Caller>,
    preview: bool,
    phase: Phase,
) -> Result<(), String> {
    let window = incoming_window(app).ok_or("INCOMING_WINDOW_UNAVAILABLE")?;
    let hwnd = window.hwnd().map_err(|_| "INCOMING_WINDOW_UNAVAILABLE")?.0;
    let prefs = app.state::<Arc<Library>>().preferences();
    let placement = placement(&window, prefs.incoming_monitor.as_deref())?;
    empty_region(hwnd);
    let position_ok = unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            placement.x,
            placement.y,
            placement.width,
            placement.height,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
    };
    if position_ok == 0 {
        return Err("INCOMING_WINDOW_UNAVAILABLE".into());
    }
    let animated = prefs.incoming_animation && !prefs.reduce_motion && system_motion();
    let speed = match prefs.incoming_speed {
        speed @ (50 | 75 | 100 | 125 | 150) => speed,
        _ => 100,
    };
    let scene = app.state::<Runtime>().0.lock().unwrap().start(
        caller,
        preview,
        animated,
        speed,
        placement.shift,
        phase,
    );
    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    emit(app, &scene);
    if preview {
        expire_preview(app, scene.ticket, Phase::Ringing, Duration::from_secs(8));
    }
    Ok(())
}

fn expire_preview(app: &AppHandle, ticket: u64, phase: Phase, delay: Duration) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(delay).await;
        on_ui(&app, move |app| {
            let runtime = app.state::<Runtime>();
            let mut state = runtime.0.lock().unwrap();
            if state.scene.ticket == ticket
                && state.scene.phase == phase
                && state.scene.preview
                && !state.pending
            {
                let scene = state.decide(Decision::Hide);
                drop(state);
                start_exit(app, scene);
            }
        });
    });
}

fn start_exit(app: &AppHandle, scene: Scene) {
    if !scene.animated {
        finish(app, scene.ticket);
        return;
    }
    emit(app, &scene);
    let delay = Duration::from_millis(530 * 100 / u64::from(scene.speed) + 280);
    let ticket = scene.ticket;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(delay).await;
        on_ui(&app, move |app| finish(app, ticket));
    });
}

fn finish(app: &AppHandle, ticket: u64) {
    let scene = app.state::<Runtime>().0.lock().unwrap().finish(ticket);
    let Some(scene) = scene else { return };
    if let Some(window) = incoming_window(app) {
        if let Ok(hwnd) = window.hwnd() {
            unsafe { ShowWindow(hwnd.0, SW_HIDE) };
            empty_region(hwnd.0);
        }
    }
    emit(app, &scene);
    sync_observed(app);
}

pub fn dismiss(app: &AppHandle) {
    let runtime = app.state::<Runtime>();
    let mut state = runtime.0.lock().unwrap();
    if (state.scene.phase == Phase::Ringing
        || state.scene.preview && state.scene.phase == Phase::Accepted)
        && !state.pending
    {
        let scene = state.decide(Decision::Hide);
        drop(state);
        start_exit(app, scene);
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Accept,
    Reject,
    Hide,
}

#[tauri::command]
pub fn voks_incoming_scene(window: WebviewWindow) -> Result<Scene, String> {
    check_window(&window)?;
    Ok(window.state::<Runtime>().0.lock().unwrap().scene.clone())
}

#[tauri::command]
pub fn voks_incoming_preview(window: WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("INCOMING_WINDOW_UNAVAILABLE".into());
    }
    let runtime = window.state::<Runtime>();
    let state = runtime.0.lock().unwrap();
    if state.observed.is_some()
        || state.active.is_some()
        || (!state.scene.preview && state.scene.phase != Phase::Hidden)
    {
        return Err("INCOMING_CALL_IN_PROGRESS".into());
    }
    drop(state);
    start(window.app_handle(), None, true, Phase::Ringing)
}

#[tauri::command]
pub async fn voks_incoming_action(
    window: WebviewWindow,
    ticket: u64,
    decision: Decision,
) -> Result<(), String> {
    check_window(&window)?;
    respond(window.app_handle().clone(), ticket, decision).await
}

pub async fn hotkey_response(app: &AppHandle, accept: bool) -> Result<bool, String> {
    let ticket = {
        let runtime = app.state::<Runtime>();
        let state = runtime.0.lock().unwrap();
        if state.scene.phase != Phase::Ringing || state.scene.preview {
            return Ok(false);
        }
        if state.pending { return Ok(true); }
        state.scene.ticket
    };
    let decision = if accept { Decision::Accept } else { Decision::Reject };
    respond(app.clone(), ticket, decision).await.map(|()| true)
}

async fn respond(app: AppHandle, ticket: u64, decision: Decision) -> Result<(), String> {
    let call_id = {
        let runtime = app.state::<Runtime>();
        let mut state = runtime.0.lock().unwrap();
        let close_preview = state.scene.phase == Phase::Accepted
            && state.scene.preview
            && decision == Decision::Hide;
        if state.scene.ticket != ticket
            || (state.scene.phase != Phase::Ringing && !close_preview)
            || state.pending
        {
            return Err("INCOMING_CALL_CHANGED".into());
        }
        state.pending = true;
        state
            .scene
            .caller
            .as_ref()
            .map(|caller| caller.call_id.clone())
    };
    let result = if let Some(call_id) = call_id.filter(|_| decision != Decision::Hide) {
        let phone = app.state::<PhoneController>().inner().clone();
        let command = PhoneCommand::incoming_response(call_id, decision == Decision::Accept);
        crate::blocking(move || phone.submit(command).map(|_| ())).await
    } else {
        Ok(())
    };
    let succeeded = result.is_ok();
    on_ui(&app, move |app| {
        let runtime = app.state::<Runtime>();
        let mut state = runtime.0.lock().unwrap();
        if state.scene.ticket != ticket || !state.pending {
            return;
        }
        if succeeded {
            let scene = state.decide(decision);
            let deadline = state.active.as_ref().and_then(|active| active.deadline);
            drop(state);
            if decision == Decision::Accept {
                emit(app, &scene);
                if scene.preview {
                    expire_preview(app, ticket, Phase::Accepted, Duration::from_secs(30));
                } else if let Some(deadline) = deadline {
                    reconcile_at(app, deadline);
                }
                sync_observed(app);
            } else {
                start_exit(app, scene);
            }
        } else {
            state.pending = false;
            drop(state);
            sync_observed(app);
        }
    });
    result
}

#[tauri::command]
pub fn voks_incoming_drag(window: WebviewWindow, ticket: u64) -> Result<(), String> {
    check_window(&window)?;
    let runtime = window.state::<Runtime>();
    let state = runtime.0.lock().unwrap();
    if state.scene.ticket != ticket
        || !matches!(state.scene.phase, Phase::Ringing | Phase::Accepted)
    {
        return Err("INCOMING_CALL_CHANGED".into());
    }
    drop(state);
    window
        .start_dragging()
        .map_err(|_| "INCOMING_WINDOW_UNAVAILABLE".into())
}

#[tauri::command]
pub fn voks_incoming_open_call(window: WebviewWindow, ticket: u64) -> Result<(), String> {
    check_window(&window)?;
    let runtime = window.state::<Runtime>();
    let state = runtime.0.lock().unwrap();
    if state.scene.ticket != ticket || state.scene.phase != Phase::Accepted || state.scene.preview {
        return Err("INCOMING_CALL_CHANGED".into());
    }
    drop(state);
    crate::desktop_runtime::show(window.app_handle());
    Ok(())
}

#[tauri::command]
pub fn voks_incoming_finished(window: WebviewWindow, ticket: u64) -> Result<(), String> {
    check_window(&window)?;
    finish(window.app_handle(), ticket);
    Ok(())
}

fn check_window(window: &WebviewWindow) -> Result<(), String> {
    (window.label() == LABEL)
        .then_some(())
        .ok_or_else(|| "INCOMING_WINDOW_UNAVAILABLE".into())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    id: String,
    name: String,
    width: u32,
    height: u32,
    primary: bool,
}

fn display_values(monitor: &Monitor) -> (String, String) {
    let fallback = format!("{}:{}", monitor.position().x, monitor.position().y);
    let Some(device) = monitor.name() else {
        return (fallback, "Монитор".into());
    };
    let name: Vec<_> = device.encode_utf16().chain([0]).collect();
    let mut info = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    if unsafe { EnumDisplayDevicesW(name.as_ptr(), 0, &mut info, EDD_GET_DEVICE_INTERFACE_NAME) }
        == 0
    {
        return (device.clone(), "Монитор".into());
    }
    let utf16 = |data: &[u16]| {
        String::from_utf16_lossy(&data[..data.iter().position(|ch| *ch == 0).unwrap_or(data.len())])
    };
    let key = utf16(&info.DeviceID);
    let name = utf16(&info.DeviceString);
    (
        if key.is_empty() { device.clone() } else { key },
        if name.is_empty() {
            "Монитор".into()
        } else {
            name
        },
    )
}

#[tauri::command]
pub fn voks_incoming_monitors(window: WebviewWindow) -> Result<Vec<Display>, String> {
    let primary = window.primary_monitor().ok().flatten();
    let available = window
        .available_monitors()
        .map_err(|_| "INCOMING_MONITOR_UNAVAILABLE")?;
    Ok(available
        .iter()
        .map(|monitor| {
            let (id, name) = display_values(monitor);
            Display {
                id,
                name,
                width: monitor.size().width,
                height: monitor.size().height,
                primary: primary
                    .as_ref()
                    .is_some_and(|item| item.position() == monitor.position()),
            }
        })
        .collect())
}

struct Placement {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    shift: f64,
}

impl Placement {
    fn new(work: RECT, screen_bottom: i32, scale: f64) -> Self {
        let desired_tray = (TRAY * scale).round() as i32;
        let tray = (screen_bottom - work.bottom).clamp(0, desired_tray);
        let bottom = work.bottom + tray;
        let width = ((WIDTH * scale).round() as i32).clamp(1, (work.right - work.left).max(1));
        let height = ((HEIGHT * scale).round() as i32).clamp(1, (bottom - work.top).max(1));
        Self {
            x: work.right - width,
            y: bottom - height,
            width,
            height,
            shift: TRAY - f64::from(tray) / scale,
        }
    }
}

fn placement(window: &WebviewWindow, desired: Option<&str>) -> Result<Placement, String> {
    let available = window.available_monitors().unwrap_or_default();
    let selected = desired.and_then(|id| {
        available
            .iter()
            .find(|monitor| display_values(monitor).0 == id)
    });
    let primary = window.primary_monitor().ok().flatten();
    let monitor = selected
        .or(primary.as_ref())
        .or(available.first())
        .ok_or("INCOMING_MONITOR_UNAVAILABLE")?;
    let work = monitor.work_area();
    let rect = RECT {
        left: work.position.x,
        top: work.position.y,
        right: work.position.x + work.size.width as i32,
        bottom: work.position.y + work.size.height as i32,
    };
    Ok(Placement::new(
        rect,
        monitor.position().y + monitor.size().height as i32,
        monitor.scale_factor(),
    ))
}

fn set_dwm(hwnd: HWND, attribute: i32, value: i32) {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute as u32,
            ptr::from_ref(&value).cast(),
            size_of::<i32>() as u32,
        )
    };
}

fn system_motion() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            ptr::from_mut(&mut enabled).cast(),
            0,
        )
    };
    enabled != 0
}

fn empty_region(hwnd: HWND) {
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        if !region.is_null() && SetWindowRgn(hwnd, region, 1) == 0 {
            DeleteObject(region);
        }
    }
}

#[derive(Deserialize)]
pub struct Shape {
    outer: Vec<[f64; 2]>,
    inner: Option<Vec<[f64; 2]>>,
}

fn polygon(points: &[[f64; 2]], scale: f64, bounds: &RECT) -> Vec<POINT> {
    points
        .iter()
        .map(|[x, y]| POINT {
            x: (x * scale)
                .round()
                .clamp(-1.0, f64::from(bounds.right) + 1.0) as i32,
            y: (y * scale)
                .round()
                .clamp(-1.0, f64::from(bounds.bottom) + 1.0) as i32,
        })
        .collect()
}

#[tauri::command]
pub fn voks_incoming_shape(
    window: WebviewWindow,
    ticket: u64,
    shapes: Vec<Shape>,
) -> Result<(), String> {
    check_window(&window)?;
    let runtime = window.state::<Runtime>();
    let state = runtime.0.lock().unwrap();
    if state.scene.ticket != ticket || state.scene.phase == Phase::Hidden {
        return Ok(());
    }
    drop(state);
    let valid = |points: &[[f64; 2]]| {
        (3..=72).contains(&points.len())
            && points.iter().all(|[x, y]| x.is_finite() && y.is_finite())
    };
    if shapes.len() > 3
        || shapes.iter().any(|shape| {
            !valid(&shape.outer) || shape.inner.as_deref().is_some_and(|points| !valid(points))
        })
    {
        return Err("INCOMING_SHAPE_INVALID".into());
    }
    let hwnd = window.hwnd().map_err(|_| "INCOMING_WINDOW_UNAVAILABLE")?.0;
    let mut bounds = RECT::default();
    unsafe {
        if GetClientRect(hwnd, &mut bounds) == 0 {
            return Err("INCOMING_WINDOW_UNAVAILABLE".into());
        }
        let scale = f64::from(GetDpiForWindow(hwnd).max(96)) / 96.0;
        let region = CreateRectRgn(0, 0, 0, 0);
        if region.is_null() {
            return Err("INCOMING_SHAPE_INVALID".into());
        }
        for shape in shapes {
            let points = polygon(&shape.outer, scale, &bounds);
            let piece = CreatePolygonRgn(points.as_ptr(), points.len() as i32, WINDING);
            if piece.is_null() {
                continue;
            }
            if let Some(hole) = shape.inner {
                let points = polygon(&hole, scale, &bounds);
                let hole = CreatePolygonRgn(points.as_ptr(), points.len() as i32, WINDING);
                if !hole.is_null() {
                    CombineRgn(piece, piece, hole, RGN_DIFF);
                    DeleteObject(hole);
                }
            }
            CombineRgn(region, region, piece, RGN_OR);
            DeleteObject(piece);
        }
        if SetWindowRgn(hwnd, region, 1) == 0 {
            DeleteObject(region);
            return Err("INCOMING_SHAPE_INVALID".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_uses_the_work_area_and_scales_on_a_negative_origin_display() {
        let work = RECT {
            left: -1920,
            top: 0,
            right: -80,
            bottom: 1080,
        };
        let placement = Placement::new(work, 1080, 1.5);
        assert_eq!(
            (placement.x, placement.y, placement.width, placement.height),
            (-770, 672, 690, 408)
        );
        assert_eq!(placement.shift, 37.0);
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let placement = Placement::new(work, 1080, 1.0);
        assert_eq!(
            (placement.x, placement.y, placement.width, placement.height),
            (1460, 797, 460, 272)
        );
        assert_eq!(placement.shift, 0.0);
    }

    #[test]
    fn old_animation_completion_cannot_hide_a_new_notification() {
        let mut state = State::default();
        let first = state.start(None, true, true, 100, 0.0, Phase::Ringing);
        state.decide(Decision::Reject);
        let second = state.start(None, true, true, 75, 0.0, Phase::Ringing);
        assert!(state.finish(first.ticket).is_none());
        assert_eq!(state.scene.phase, Phase::Ringing);
        state.decide(Decision::Accept);
        assert!(state.finish(second.ticket).is_none());
        state.decide(Decision::Hide);
        assert_eq!(state.finish(second.ticket).unwrap().phase, Phase::Hidden);
    }

    fn caller(id: &str) -> Caller {
        Caller {
            call_id: id.into(),
            name: None,
            number: None,
            hidden_number: true,
        }
    }

    #[test]
    fn accepted_call_stays_until_the_phone_reports_its_end() {
        let mut state = State::default();
        let scene = state.start(Some(caller("first")), false, true, 100, 0.0, Phase::Ringing);
        state.decide(Decision::Accept);
        assert_eq!(state.scene.phase, Phase::Accepted);
        assert!(state.finish(scene.ticket).is_none());

        let now = Instant::now();
        let active = state.active.as_mut().unwrap();
        active.set_presence(CallPresence::Connected, now);
        assert!(state.reconcile(now + Duration::from_secs(60)).is_none());

        let active = state.active.as_mut().unwrap();
        active.set_presence(CallPresence::Offline, now);
        assert!(state.reconcile(now + Duration::from_secs(15)).is_none());
        state
            .active
            .as_mut()
            .unwrap()
            .set_presence(CallPresence::Ended, now);
        assert!(matches!(state.reconcile(now), Some(Change::Retract(_))));
        assert_eq!(state.finish(scene.ticket).unwrap().phase, Phase::Hidden);
    }

    #[test]
    fn declining_a_second_call_returns_to_the_first_conversation() {
        let mut state = State::default();
        state.start(Some(caller("first")), false, true, 100, 0.0, Phase::Ringing);
        state.decide(Decision::Accept);
        state
            .active
            .as_mut()
            .unwrap()
            .set_presence(CallPresence::Connected, Instant::now());
        state.observed = Some(caller("second"));
        let Some(Change::Show(second, Phase::Ringing)) = state.reconcile(Instant::now()) else {
            panic!("a new call should ring while another conversation is active");
        };
        let second = state.start(Some(second), false, true, 100, 0.0, Phase::Ringing);
        state.decide(Decision::Reject);
        state.finish(second.ticket).unwrap();
        let Some(Change::Show(first, Phase::Accepted)) = state.reconcile(Instant::now()) else {
            panic!("the first conversation should be restored");
        };
        assert_eq!(first.call_id, "first");
    }
}
