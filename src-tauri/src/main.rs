// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    use gitmage_lib::agent_permissions;
    match std::env::args_os()
        .nth(1)
        .and_then(|argument| argument.into_string().ok())
        .as_deref()
    {
        Some(agent_permissions::HOOK_ARGUMENT) => agent_permissions::run_hook(false),
        Some(agent_permissions::COPILOT_HOOK_ARGUMENT) => agent_permissions::run_hook(true),
        Some(agent_permissions::NOTICE_ARGUMENT) => agent_permissions::run_notice_hook(),
        _ => gitmage_lib::run(),
    }
}
