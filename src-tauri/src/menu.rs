//! Native window menu (SPEC §M7). GitKraken-style File / Edit / GitMage menus.
//!
//! Edit actions target the focused webview field. Linux calls WebKitGTK
//! directly so editing works under Wayland. Custom items emit a `"menu"`
//! event carrying their id; the webview listens and performs the action (open
//! repo, settings, clone, init, open-in-editor/terminal/finder, update check).

use tauri::menu::{AboutMetadata, Menu, MenuItem, PredefinedMenuItem, Submenu};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use tauri::Manager;
use tauri::{AppHandle, Emitter, Runtime};

/// Build the application menu. Wired via `Builder::menu`.
///
/// macOS gets the conventional app menu (About / Services / Hide / Quit under a
/// "GitMage" menu). Windows/Linux have no app-menu convention and don't support
/// the Services/Hide/Show-All predefined items, so those platforms fold the
/// app-level actions into File + a Help menu instead.
// Explicit `return` per cfg branch keeps the two platform arms unambiguous (only
// one is ever compiled); that's clearer here than relying on tail-expr position.
#[allow(clippy::needless_return)]
pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let about = AboutMetadata {
        name: Some("GitMage".into()),
        version: Some(env!("CARGO_PKG_VERSION").into()),
        ..Default::default()
    };

    // OS-appropriate label for the "reveal folder in the file manager" item.
    let reveal_label = if cfg!(target_os = "windows") {
        "Reveal in Explorer"
    } else if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else {
        "Reveal in File Manager"
    };

    // Items shared across platforms.
    let clone = MenuItem::with_id(app, "clone", "Clone…", true, None::<&str>)?;
    let init = MenuItem::with_id(app, "init", "New Repository…", true, None::<&str>)?;
    let open_repo = MenuItem::with_id(
        app,
        "open_repo",
        "Open Repository…",
        true,
        Some("CmdOrCtrl+O"),
    )?;
    let close_repo = MenuItem::with_id(
        app,
        "close_repo",
        "Close Repository",
        true,
        Some("CmdOrCtrl+W"),
    )?;
    let open_editor = MenuItem::with_id(app, "open_editor", "Open in VS Code", true, None::<&str>)?;
    let open_terminal =
        MenuItem::with_id(app, "open_terminal", "Open in Terminal", true, None::<&str>)?;
    let open_finder = MenuItem::with_id(app, "open_finder", reveal_label, true, None::<&str>)?;
    let check_update = MenuItem::with_id(
        app,
        "check_update",
        "Check for Updates…",
        true,
        None::<&str>,
    )?;
    let settings = MenuItem::with_id(app, "settings", "Preferences…", true, Some("CmdOrCtrl+,"))?;
    let profiles = MenuItem::with_id(app, "profiles", "Profiles…", true, None::<&str>)?;

    #[cfg(not(target_os = "macos"))]
    let edit_menu = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &MenuItem::with_id(app, "edit_undo", "Undo", true, None::<&str>)?,
            &MenuItem::with_id(app, "edit_redo", "Redo", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "edit_cut", "Cut", true, None::<&str>)?,
            &MenuItem::with_id(app, "edit_copy", "Copy", true, None::<&str>)?,
            &MenuItem::with_id(app, "edit_paste", "Paste", true, None::<&str>)?,
            &MenuItem::with_id(app, "edit_select_all", "Select All", true, None::<&str>)?,
        ],
    )?;

    #[cfg(target_os = "macos")]
    let edit_menu = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;

    let mac = cfg!(target_os = "macos");
    let tab_modifier = if mac { "Cmd+Option" } else { "Ctrl+Shift" };
    let previous = if mac {
        "Cmd+Option+Left"
    } else {
        "Ctrl+PageUp"
    };
    let next = if mac {
        "Cmd+Option+Right"
    } else {
        "Ctrl+PageDown"
    };
    // These are dock shortcuts and are handled by the webview so typing in
    // other fields does not open or close a terminal tab.
    let mut tab_items = vec![
        MenuItem::with_id(
            app,
            "terminal_tab:new",
            format!("New Tab ({tab_modifier}+N)"),
            true,
            None::<&str>,
        )?,
        MenuItem::with_id(
            app,
            "terminal_tab:close",
            format!("Close Tab ({tab_modifier}+W)"),
            true,
            None::<&str>,
        )?,
        MenuItem::with_id(
            app,
            "terminal_tab:previous",
            format!("Previous Tab ({previous})"),
            true,
            None::<&str>,
        )?,
        MenuItem::with_id(
            app,
            "terminal_tab:next",
            format!("Next Tab ({next})"),
            true,
            None::<&str>,
        )?,
    ];
    for index in 1..=9 {
        tab_items.push(MenuItem::with_id(
            app,
            format!("terminal_tab:jump:{index}"),
            format!("Go to Tab {index} ({tab_modifier}+{index})"),
            true,
            None::<&str>,
        )?);
    }
    let tab_refs = tab_items
        .iter()
        .map(|item| item as &dyn tauri::menu::IsMenuItem<R>)
        .collect::<Vec<_>>();
    let terminal_tabs = Submenu::with_items(app, "Terminal Tabs", true, &tab_refs)?;

    let window_menu = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
            &PredefinedMenuItem::fullscreen(app, None)?,
            &terminal_tabs,
        ],
    )?;

    #[cfg(target_os = "macos")]
    {
        let app_menu = Submenu::with_items(
            app,
            "GitMage",
            true,
            &[
                &PredefinedMenuItem::about(app, Some("About GitMage"), Some(about))?,
                &PredefinedMenuItem::separator(app)?,
                &check_update,
                &settings,
                &profiles,
                &PredefinedMenuItem::separator(app)?,
                &PredefinedMenuItem::services(app, None)?,
                &PredefinedMenuItem::separator(app)?,
                &PredefinedMenuItem::hide(app, None)?,
                &PredefinedMenuItem::hide_others(app, None)?,
                &PredefinedMenuItem::show_all(app, None)?,
                &PredefinedMenuItem::separator(app)?,
                &PredefinedMenuItem::quit(app, None)?,
            ],
        )?;
        let open_zed = MenuItem::with_id(app, "open_zed", "Open in Zed", true, None::<&str>)?;
        let file_menu = Submenu::with_items(
            app,
            "File",
            true,
            &[
                &clone,
                &init,
                &open_repo,
                &close_repo,
                &PredefinedMenuItem::separator(app)?,
                &open_editor,
                &open_zed,
                &open_terminal,
                &open_finder,
            ],
        )?;
        return Menu::with_items(app, &[&app_menu, &file_menu, &edit_menu, &window_menu]);
    }

    #[cfg(not(target_os = "macos"))]
    {
        let file_menu = Submenu::with_items(
            app,
            "File",
            true,
            &[
                &clone,
                &init,
                &open_repo,
                &close_repo,
                &PredefinedMenuItem::separator(app)?,
                &open_editor,
                &open_terminal,
                &open_finder,
                &PredefinedMenuItem::separator(app)?,
                &settings,
                &profiles,
                &PredefinedMenuItem::separator(app)?,
                &PredefinedMenuItem::quit(app, Some("Exit"))?,
            ],
        )?;
        let help_menu = Submenu::with_items(
            app,
            "Help",
            true,
            &[
                &check_update,
                &PredefinedMenuItem::about(app, Some("About GitMage"), Some(about))?,
            ],
        )?;
        return Menu::with_items(app, &[&file_menu, &edit_menu, &window_menu, &help_menu]);
    }
}

/// Forward custom menu items to the webview. Wired via `Builder::on_menu_event`.
pub fn on_event<R: Runtime>(app: &AppHandle<R>, event: tauri::menu::MenuEvent) {
    let id = event.id().0.as_str();
    #[cfg(target_os = "windows")]
    if let Some(key) = windows_edit_key(id) {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.clone().run_on_main_thread(move || {
                if let Ok(hwnd) = window.hwnd() {
                    send_windows_edit_key(hwnd.0, key);
                }
            });
        }
        return;
    }
    #[cfg(target_os = "linux")]
    {
        use webkit2gtk::WebViewExt;

        let command = match id {
            "edit_undo" => Some("Undo"),
            "edit_redo" => Some("Redo"),
            "edit_cut" => Some("Cut"),
            "edit_copy" => Some("Copy"),
            "edit_paste" => Some("Paste"),
            "edit_select_all" => Some("SelectAll"),
            _ => None,
        };
        if let Some(command) = command {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window
                    .with_webview(move |webview| webview.inner().execute_editing_command(command));
            }
            return;
        }
    }

    if id.starts_with("terminal_tab:")
        || matches!(
            id,
            "check_update"
                | "settings"
                | "profiles"
                | "clone"
                | "init"
                | "open_repo"
                | "close_repo"
                | "open_editor"
                | "open_zed"
                | "open_terminal"
                | "open_finder"
        )
    {
        let _ = app.emit("menu", id.to_string());
    }
}

#[cfg(target_os = "windows")]
fn windows_edit_key(id: &str) -> Option<u16> {
    let key = match id {
        "edit_undo" => b'Z',
        "edit_redo" => b'Y',
        "edit_cut" => b'X',
        "edit_copy" => b'C',
        "edit_paste" => b'V',
        "edit_select_all" => b'A',
        _ => return None,
    };
    Some(u16::from(key))
}

#[cfg(target_os = "windows")]
fn send_windows_edit_key(hwnd: windows_sys::Win32::Foundation::HWND, key: u16) {
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{
            GetKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            VK_CONTROL, VK_MENU, VK_SHIFT,
        },
        WindowsAndMessaging::GetForegroundWindow,
    };

    // Let the focused control handle the same native chord as the keyboard.
    // A native menu click may lose focus before this main-thread callback runs.
    unsafe {
        if GetForegroundWindow() != hwnd
            || [VK_CONTROL, VK_MENU, VK_SHIFT]
                .iter()
                .any(|modifier| GetKeyState(i32::from(*modifier)) < 0)
        {
            return;
        }
        let inputs = [
            (VK_CONTROL, 0),
            (key, 0),
            (key, KEYEVENTF_KEYUP),
            (VK_CONTROL, KEYEVENTF_KEYUP),
        ]
        .map(|(virtual_key, flags)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: virtual_key,
                    dwFlags: flags,
                    ..KEYBDINPUT::default()
                },
            },
        });
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn windows_edit_menu_delivers_undo_to_the_focused_control() {
        use std::{ptr::null, thread};
        use windows_sys::Win32::System::StationsAndDesktops::{
            CloseDesktop, CreateDesktopW, OpenInputDesktop, SetThreadDesktop, SwitchDesktop,
            DESKTOP_CREATEWINDOW, DESKTOP_JOURNALPLAYBACK, DESKTOP_READOBJECTS,
            DESKTOP_SWITCHDESKTOP, DESKTOP_WRITEOBJECTS,
        };

        // SendInput targets the active desktop. Isolate the fixture from the shell
        // and restore the original desktop even if an assertion fails.
        unsafe {
            let original = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
            assert!(!original.is_null(), "cannot open the interactive desktop");
            let name: Vec<u16> = format!("GitMageUndoTest-{}\0", std::process::id())
                .encode_utf16()
                .collect();
            let desktop = CreateDesktopW(
                name.as_ptr(),
                null(),
                null(),
                0,
                DESKTOP_CREATEWINDOW
                    | DESKTOP_JOURNALPLAYBACK
                    | DESKTOP_READOBJECTS
                    | DESKTOP_SWITCHDESKTOP
                    | DESKTOP_WRITEOBJECTS,
                null(),
            );
            if desktop.is_null() {
                let error = std::io::Error::last_os_error();
                CloseDesktop(original);
                panic!("cannot create the Undo test desktop: {error}");
            }
            let handle = desktop as usize;
            let result = thread::spawn(move || {
                let desktop = handle as _;
                assert_ne!(SetThreadDesktop(desktop), 0);
                assert_ne!(SwitchDesktop(desktop), 0);
                check_undo_in_focused_control();
            })
            .join();
            let restored = SwitchDesktop(original);
            CloseDesktop(desktop);
            CloseDesktop(original);
            assert_ne!(restored, 0, "cannot restore the original desktop");
            result.unwrap();
        }
    }

    fn check_undo_in_focused_control() {
        use std::{
            ptr::null_mut,
            thread,
            time::{Duration, Instant},
        };
        use windows_sys::{
            core::w,
            Win32::UI::{
                Input::KeyboardAndMouse::{GetFocus, SetFocus},
                WindowsAndMessaging::{
                    CreateWindowExW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
                    GetWindowTextW, PeekMessageW, SendMessageW, SetForegroundWindow, ShowWindow,
                    TranslateMessage, MSG, PM_REMOVE, SW_SHOW, WS_CHILD, WS_OVERLAPPEDWINDOW,
                    WS_VISIBLE, WM_CHAR, WM_KEYDOWN, WM_KEYUP,
                },
            },
        };

        const EM_SETSEL: u32 = 0x00B1;
        const EM_REPLACESEL: u32 = 0x00C2;
        const EM_CANUNDO: u32 = 0x00C6;

        unsafe {
            let window = CreateWindowExW(
                0,
                w!("STATIC"),
                w!("Edit menu fixture"),
                WS_OVERLAPPEDWINDOW,
                20,
                20,
                300,
                180,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            assert!(!window.is_null());
            let edit = CreateWindowExW(
                0,
                w!("EDIT"),
                w!("Before"),
                WS_VISIBLE | WS_CHILD,
                10,
                10,
                180,
                30,
                window,
                null_mut(),
                null_mut(),
                null_mut(),
            );
            assert!(!edit.is_null());
            ShowWindow(window, SW_SHOW);
            SetForegroundWindow(window);
            SetFocus(edit);
            assert_eq!(GetForegroundWindow(), window);
            assert_eq!(GetFocus(), edit);
            SendMessageW(edit, EM_SETSEL, 0, -1);
            SendMessageW(edit, EM_REPLACESEL, 1, w!("After") as isize);

            let text = || {
                let mut value = [0; 32];
                let len = GetWindowTextW(edit, value.as_mut_ptr(), value.len() as i32);
                String::from_utf16_lossy(&value[..len as usize])
            };
            assert_eq!(text(), "After");
            assert_ne!(SendMessageW(edit, EM_CANUNDO, 0, 0), 0);
            send_windows_edit_key(window, windows_edit_key("edit_undo").unwrap());

            let deadline = Instant::now() + Duration::from_secs(3);
            let mut keys = Vec::new();
            while text() != "Before" && Instant::now() < deadline {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if matches!(message.message, WM_CHAR | WM_KEYDOWN | WM_KEYUP) {
                        keys.push((message.message, message.wParam));
                    }
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                thread::sleep(Duration::from_millis(10));
            }
            let actual = text();
            DestroyWindow(window);
            assert_eq!(actual, "Before", "received keyboard messages: {keys:?}");
        }
    }
}
