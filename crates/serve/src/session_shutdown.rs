//! OS session termination is owned by the recorder host, including when the
//! Flutter window is hidden or disconnected. Ordinary Quit keeps its existing
//! refusal to terminate an active take.

#[cfg(test)]
pub(crate) async fn finalize(recorder: &crate::recorder::Recorder) -> Result<(), String> {
    finalize_with_annotations(recorder, None).await
}

#[cfg(any(windows, unix, test))]
async fn stop(recorder: &crate::recorder::Recorder) -> Result<serde_json::Value, String> {
    let id = getrandom::u64().map_err(|e| e.to_string())?;
    Ok(recorder
        .request(serde_json::json!({
            "op": "command", "command": {
                "request_id": format!("session-end-{id}"),
                "action": "stop", "args": {}
            }
        }))
        .await)
}

/// Waits while the inputs are being changed. True when they were. The caller
/// limits the time.
#[cfg(any(windows, unix, test))]
async fn inputs_settled(recorder: &crate::recorder::Recorder) -> bool {
    let mut waited = false;
    loop {
        let state = recorder.request(serde_json::json!({"op":"state"})).await;
        if state["soundcheck_pending"] != true {
            return waited;
        }
        waited = true;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

#[cfg(any(windows, unix, test))]
async fn finalize_with_annotations(
    recorder: &crate::recorder::Recorder,
    annotations: Option<&crate::recording_annotations::AnnotationService>,
) -> Result<(), String> {
    if let Some(routes) = recorder.insert_routes() {
        routes.release_all().await;
    }
    let mut response = stop(recorder).await?;
    // A change of the inputs that runs is only told to end, and puts the live
    // ones back by itself.
    if inputs_settled(recorder).await && response["ok"] != true {
        response = stop(recorder).await?;
    }
    if response["ok"] != true {
        return Err(response["error"]
            .as_str()
            .unwrap_or("could not finalize recording")
            .into());
    }
    if let Some(service) = annotations {
        service.finish().await;
    }
    let state = recorder.request(serde_json::json!({"op":"state"})).await;
    if state["input_mode"] == "soundcheck" && state["manual_routing"] != true {
        // Nobody may be there to do it at the next start.
        let response = recorder
            .request(serde_json::json!({
                "op": "command", "command": {
                    "request_id": format!("session-end-{}", getrandom::u64().map_err(|e| e.to_string())?),
                    "action": "return_live", "args": {}
                }
            }))
            .await;
        if response["ok"] != true {
            return Err(response["error"]
                .as_str()
                .unwrap_or("could not restore the live inputs")
                .into());
        }
    }
    let response = recorder.request(serde_json::json!({"op":"shutdown"})).await;
    if response["ok"] != true {
        return Err(response["error"]
            .as_str()
            .unwrap_or("could not close recorder")
            .into());
    }
    Ok(())
}

/// A stop from the system, the container or the terminal. A running take is
/// saved first. A second signal ends the program at once.
#[cfg(unix)]
pub(crate) struct StopSignal(tokio::task::JoinHandle<()>);

#[cfg(unix)]
impl StopSignal {
    pub(crate) fn start(
        recorder: Option<crate::recorder::Recorder>,
        annotations: Option<crate::recording_annotations::AnnotationService>,
        shutdown: std::sync::Arc<tokio::sync::Notify>,
    ) -> std::io::Result<Self> {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        Ok(Self(tokio::spawn(async move {
            asked(&mut terminate, &mut interrupt).await;
            let ending = async {
                if let Some(recorder) = &recorder {
                    let saved = tokio::time::timeout(
                        std::time::Duration::from_secs(20),
                        finalize_with_annotations(recorder, annotations.as_ref()),
                    )
                    .await;
                    if !matches!(saved, Ok(Ok(()))) {
                        eprintln!("openfader-serve: the recording could not be closed and is repaired at the next start: {saved:?}");
                    }
                }
                shutdown.notify_one();
                std::future::pending::<()>().await;
            };
            tokio::select! {
                () = ending => {}
                () = asked(&mut terminate, &mut interrupt) => std::process::exit(1),
            }
        })))
    }
}

#[cfg(unix)]
async fn asked(
    terminate: &mut tokio::signal::unix::Signal,
    interrupt: &mut tokio::signal::unix::Signal,
) {
    tokio::select! {
        _ = terminate.recv() => {}
        _ = interrupt.recv() => {}
    }
}

#[cfg(unix)]
impl Drop for StopSignal {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(windows)]
pub(crate) use windows::SessionWindow;

#[cfg(windows)]
mod windows {
    use std::{io, ptr, sync::Arc};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy},
            Threading::SetProcessShutdownParameters,
        },
        UI::WindowsAndMessaging::*,
    };

    static NEXT_WINDOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    struct Context {
        runtime: tokio::runtime::Handle,
        recorder: crate::recorder::Recorder,
        shutdown: Arc<tokio::sync::Notify>,
        annotations: Option<crate::recording_annotations::AnnotationService>,
    }

    pub(crate) struct SessionWindow(usize);
    impl SessionWindow {
        #[cfg(test)]
        pub(crate) fn start(
            recorder: crate::recorder::Recorder,
            shutdown: Arc<tokio::sync::Notify>,
        ) -> io::Result<Self> {
            Self::start_with_annotations(recorder, shutdown, None)
        }
        pub(crate) fn start_with_annotations(
            recorder: crate::recorder::Recorder,
            shutdown: Arc<tokio::sync::Notify>,
            annotations: Option<crate::recording_annotations::AnnotationService>,
        ) -> io::Result<Self> {
            let context = Context {
                runtime: tokio::runtime::Handle::current(),
                recorder,
                shutdown,
                annotations,
            };
            let (ready, receive) = std::sync::mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name("session-shutdown".into())
                .spawn(move || {
                    let mut context = Box::new(context);
                    let class: Vec<u16> = format!(
                        "OpenFader.Recorder.Session.{}\0",
                        NEXT_WINDOW.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    )
                    .encode_utf16()
                    .collect();
                    let title: Vec<u16> = "OpenFader recorder\0".encode_utf16().collect();
                    // SAFETY: This thread owns the window, class strings and context
                    // until after its message loop and DestroyWindow complete.
                    unsafe {
                        let instance = GetModuleHandleW(ptr::null());
                        let descriptor = WNDCLASSW {
                            lpfnWndProc: Some(window_proc),
                            hInstance: instance,
                            lpszClassName: class.as_ptr(),
                            ..std::mem::zeroed()
                        };
                        if RegisterClassW(&descriptor) == 0 {
                            let _ = ready.send(Err(io::Error::last_os_error()));
                            return;
                        }
                        // A hidden TOP-LEVEL window receives session broadcasts;
                        // HWND_MESSAGE would silently miss them.
                        let hwnd = CreateWindowExW(
                            WS_EX_TOOLWINDOW,
                            class.as_ptr(),
                            title.as_ptr(),
                            0,
                            0,
                            0,
                            0,
                            0,
                            ptr::null_mut(),
                            ptr::null_mut(),
                            instance,
                            (&mut *context as *mut Context).cast(),
                        );
                        if hwnd.is_null() {
                            let _ = ready.send(Err(io::Error::last_os_error()));
                        } else {
                            // Finish before the UI and capture helper (default 0x280)
                            // are asked to exit. No elevated privilege is required.
                            if SetProcessShutdownParameters(0x3a0, 0) == 0 {
                                let _ = ready.send(Err(io::Error::last_os_error()));
                                DestroyWindow(hwnd);
                            } else {
                                let _ = ready.send(Ok(hwnd as usize));
                                let mut message: MSG = std::mem::zeroed();
                                while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
                                    TranslateMessage(&message);
                                    DispatchMessageW(&message);
                                }
                                if IsWindow(hwnd) != 0 {
                                    DestroyWindow(hwnd);
                                }
                            }
                        }
                        UnregisterClassW(class.as_ptr(), instance);
                    }
                })?;
            receive
                .recv()
                .map_err(|_| io::Error::other("session window failed to start"))?
                .map(Self)
        }
    }
    #[cfg(test)]
    impl SessionWindow {
        pub(crate) fn test_message(&self, message: u32, wparam: usize) -> isize {
            // SAFETY: Tests send only session messages to this owned HWND;
            // callers run on a blocking thread while the runtime remains alive.
            unsafe { SendMessageW(self.0 as HWND, message, wparam, 0) }
        }
    }
    impl Drop for SessionWindow {
        fn drop(&mut self) {
            // SAFETY: Posting is thread-safe; the window thread owns destruction.
            // Do not join: shutdown can complete while WM_ENDSESSION is returning.
            unsafe {
                PostMessageW(self.0 as HWND, WM_APP, 0, 0);
            }
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: WM_NCCREATE receives the CreateWindowExW structure. The boxed
        // context outlives this HWND and is accessed only on this window thread.
        unsafe {
            if message == WM_NCCREATE {
                let create = &*(lparam as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            }
            match message {
                WM_QUERYENDSESSION => {
                    let reason: Vec<u16> = "Saving the recording and stopping audio.\0"
                        .encode_utf16()
                        .collect();
                    ShutdownBlockReasonCreate(hwnd, reason.as_ptr());
                    1 // Answer immediately; defer cleanup until shutdown is confirmed.
                }
                WM_ENDSESSION if wparam != 0 => {
                    let context = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Context);
                    // Windows keeps this process alive until the handler returns,
                    // subject to its force-shutdown deadline/user override. Wait
                    // on the OS thread, never on the audio callback or Tokio thread.
                    let result = context.runtime.block_on(async {
                        tokio::time::timeout(
                            std::time::Duration::from_secs(20),
                            super::finalize_with_annotations(
                                &context.recorder,
                                context.annotations.as_ref(),
                            ),
                        )
                        .await
                    });
                    ShutdownBlockReasonDestroy(hwnd);
                    match result {
                        Ok(Ok(())) => context.shutdown.notify_one(),
                        other => eprintln!("openfader: session finalization failed; retain checkpoint recovery: {other:?}"),
                    }
                    0
                }
                WM_ENDSESSION => {
                    ShutdownBlockReasonDestroy(hwnd);
                    0
                }
                WM_APP => {
                    DestroyWindow(hwnd);
                    0
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    0
                }
                _ => DefWindowProcW(hwnd, message, wparam, lparam),
            }
        }
    }
}
