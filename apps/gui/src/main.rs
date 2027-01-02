#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::time::Duration;

use gles_core::cli::LaunchArgs;
use glescode_gui::icons::GlesAssetSource;
use glescode_gui::win32_util::{ProcessJobGuard, show_error_dialog};
use glescode_gui::workbench::GlesWorkbench;
use gpui::{
    App, AppContext, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use gpui_component::Root;
use gpui_component::input::{
    CopyLineDown, CopyLineUp, DeleteLine, GoToDefinition, MoveLineDown, MoveLineUp,
    SelectAllOccurrences, SelectNextOccurrence, ShowCompletions, ToggleComments,
};

fn editor_keybindings() -> Vec<KeyBinding> {
    const EDITOR_CTX: &str = "Input && mode == editor";
    vec![
        KeyBinding::new("ctrl-d", SelectNextOccurrence, Some(EDITOR_CTX)),
        KeyBinding::new("ctrl-shift-l", SelectAllOccurrences, Some(EDITOR_CTX)),
        KeyBinding::new("ctrl-/", ToggleComments, Some(EDITOR_CTX)),
        KeyBinding::new("f12", GoToDefinition, Some(EDITOR_CTX)),
        KeyBinding::new("ctrl-space", ShowCompletions, Some(EDITOR_CTX)),
        KeyBinding::new("alt-up", MoveLineUp, Some(EDITOR_CTX)),
        KeyBinding::new("alt-down", MoveLineDown, Some(EDITOR_CTX)),
        KeyBinding::new("shift-alt-up", CopyLineUp, Some(EDITOR_CTX)),
        KeyBinding::new("shift-alt-down", CopyLineDown, Some(EDITOR_CTX)),
        KeyBinding::new("ctrl-shift-k", DeleteLine, Some(EDITOR_CTX)),
    ]
}

fn bind_editor_shortcuts(cx: &mut App) {
    cx.bind_keys(editor_keybindings());
}

fn main() {
    let args = match LaunchArgs::parse(std::env::args()) {
        Ok(a) => a,
        Err(err) => {
            show_error_dialog("GlesCode", &err.to_string());
            std::process::exit(1);
        }
    };

    let _job_guard = ProcessJobGuard::attach_current_process();
    let smoke_out = args.smoke_screenshot.clone();
    let initial_title = gles_core::window_title(args.folder.as_deref());

    gpui_platform::application()
        .with_assets(GlesAssetSource)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            bind_editor_shortcuts(cx);

            let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
            let win_opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.0), px(600.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some(initial_title.clone().into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            };

            let args_for_win = args.clone();
            let open_task = cx.open_window(win_opts, move |window, cx| {
                let view = cx.new(|cx| GlesWorkbench::new(args_for_win, window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            });

            cx.activate(true);

            if let Some(target_marker) = smoke_out {
                cx.spawn(async move |cx| {
                    let handle = match open_task.await {
                        Ok(h) => h,
                        Err(_) => {
                            cx.update(|cx| cx.quit());
                            return;
                        }
                    };
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                    if let Some(parent) = target_marker.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&target_marker, "GPUI_WINDOW_READY\n");
                    let _ = handle.update(cx, |_, window, _| {
                        window.remove_window();
                    });
                    cx.update(|cx| cx.quit());
                })
                .detach();
            } else {
                open_task.detach();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_keybindings_parse_cleanly() {
        let bindings = editor_keybindings();
        assert_eq!(bindings.len(), 10);
    }
}
