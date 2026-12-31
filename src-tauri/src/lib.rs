pub mod accounts;
pub mod diagnostics;
pub mod instance_manager;
pub mod launcher_engine;
pub mod mc;
pub mod models;
pub mod modrinth;
pub mod platform;
pub mod players;
pub mod servers;
pub mod settings;

use models::*;
use std::path::PathBuf;
use tauri::{AppHandle, Window};

#[tauri::command]
async fn get_instances() -> Vec<Instance> {
    tokio::task::spawn_blocking(instance_manager::load_instances)
        .await
        .unwrap_or_default()
}

#[tauri::command]
fn create_instance(req: CreateInstanceRequest) -> Result<Instance, String> {
    instance_manager::create_instance(req)
}

#[tauri::command]
fn update_instance(instance: Instance) -> Result<Instance, String> {
    instance_manager::update_instance(instance)
}

#[tauri::command]
fn delete_instance(id: String) -> Result<(), String> {
    instance_manager::delete_instance(&id)
}

#[tauri::command]
fn open_instance_folder(id: String) -> Result<(), String> {
    let instances = instance_manager::load_instances();
    if let Some(inst) = instances.iter().find(|i| i.id == id) {
        open::that(&inst.game_dir).map_err(|e| e.to_string())?;
        Ok(())
    } else {
        Err("Instance not found".into())
    }
}

#[tauri::command]
fn pick_directory() -> Result<Option<String>, String> {
    instance_manager::pick_directory()
}

#[tauri::command]
fn pick_zip_file() -> Result<Option<String>, String> {
    instance_manager::pick_zip_file()
}

#[tauri::command]
fn import_instance_directory(source_path: String, edition: Option<String>) -> Result<Instance, String> {
    instance_manager::import_instance_directory(&source_path, edition.as_deref())
}

#[tauri::command]
fn import_instance_zip(zip_path: String, edition: Option<String>) -> Result<Instance, String> {
    instance_manager::import_instance_zip(&zip_path, edition.as_deref())
}

#[tauri::command]
fn list_instance_content(instance_id: String, subfolder: String) -> Result<Vec<instance_manager::InstanceContentItem>, String> {
    instance_manager::list_instance_content(&instance_id, &subfolder)
}

#[tauri::command]
fn toggle_instance_content(instance_id: String, subfolder: String, filename: String, enabled: bool) -> Result<(), String> {
    instance_manager::toggle_instance_content(&instance_id, &subfolder, &filename, enabled)
}

#[tauri::command]
fn delete_instance_content(instance_id: String, subfolder: String, filename: String) -> Result<(), String> {
    instance_manager::delete_instance_content(&instance_id, &subfolder, &filename)
}

#[tauri::command]
fn duplicate_instance(instance_id: String) -> Result<Instance, String> {
    instance_manager::duplicate_instance(&instance_id)
}

#[tauri::command]
fn launch_instance(app: AppHandle, instance_id: String) -> Result<String, String> {
    launcher_engine::launch_instance(app, &instance_id)
}

#[tauri::command]
fn launch_instance_to_server(
    app: AppHandle,
    instance_id: String,
    server_addr: String,
) -> Result<String, String> {
    launcher_engine::launch_instance_with_server(app, &instance_id, Some(server_addr))
}

#[tauri::command]
fn get_servers() -> Vec<servers::ManagedServer> {
    servers::load_servers()
}

#[tauri::command]
fn create_server(req: servers::CreateServerRequest) -> Result<servers::ManagedServer, String> {
    servers::create_server(req)
}

#[tauri::command]
fn update_server(server: servers::ManagedServer) -> Result<servers::ManagedServer, String> {
    servers::update_server(server)
}

#[tauri::command]
fn delete_server(id: String) -> Result<(), String> {
    servers::delete_server(&id)
}

#[tauri::command]
fn open_server_folder(id: String) -> Result<(), String> {
    let list = servers::load_servers();
    if let Some(s) = list.iter().find(|s| s.id == id) {
        open::that(&s.server_dir).map_err(|e| e.to_string())?;
        Ok(())
    } else {
        Err("Server not found".into())
    }
}

#[tauri::command]
fn get_server_statuses() -> Vec<servers::ServerRuntimeStatus> {
    servers::backends::get_server_statuses()
}

#[tauri::command]
fn start_server(app: AppHandle, server_id: String) -> Result<(), String> {
    servers::backends::start_server(app, server_id)
}

#[tauri::command]
async fn install_server(app: AppHandle, server_id: String) -> Result<(), String> {
    servers::backends::install_server(app, server_id).await
}

#[tauri::command]
fn stop_server(app: AppHandle, server_id: String) -> Result<(), String> {
    servers::backends::stop_server(&app, &server_id)
}

#[tauri::command]
fn send_server_command(server_id: String, command: String) -> Result<(), String> {
    servers::backends::send_server_command(&server_id, &command)
}

#[tauri::command]
async fn list_server_versions(engine: String) -> Result<Vec<String>, String> {
    servers::backends::list_server_versions(&engine).await
}

#[tauri::command]
fn get_server_network_settings() -> servers::ServerNetworkSettings {
    servers::load_server_settings()
}

#[tauri::command]
fn save_server_network_settings(settings: servers::ServerNetworkSettings) -> Result<(), String> {
    servers::save_server_settings(&settings)
}

#[tauri::command]
fn detect_tunnelers() -> Vec<servers::TunnelerTool> {
    servers::network::detect_tunnelers()
}

#[tauri::command]
async fn start_server_tunneler(
    app: AppHandle,
    server_id: String,
    tool: String,
    custom_cmd: Option<String>,
) -> Result<(), String> {
    servers::backends::start_tunneler_for_server(app, server_id, tool, custom_cmd).await
}

#[tauri::command]
async fn stop_server_tunneler(app: AppHandle, server_id: String) -> Result<(), String> {
    servers::backends::stop_tunneler_for_server(app, server_id).await
}

#[tauri::command]
async fn recheck_server_connectivity(app: AppHandle, server_id: String) -> Result<(), String> {
    servers::backends::recheck_connectivity_for_server(app, server_id).await
}

#[tauri::command]
async fn approve_server_join(
    app: AppHandle,
    server_id: String,
    request_id: String,
    approved: bool,
) -> Result<(), String> {
    servers::backends::approve_server_join(app, server_id, request_id, approved).await
}

#[tauri::command]
async fn check_coordination_health(coord_url: String) -> Result<serde_json::Value, String> {
    servers::coord::check_coordination_health(&coord_url).await
}

#[tauri::command]
async fn lookup_invite_code(coord_url: String, code: String) -> Result<servers::ResolvedInvite, String> {
    servers::coord::lookup_invite_code(&coord_url, &code).await
}

#[tauri::command]
async fn join_server_by_code(
    code: String,
    username: String,
) -> Result<servers::JoinSessionResult, String> {
    let cfg = servers::load_server_settings();
    servers::coord::connect_with_invite_code(&cfg, &code, &username).await
}

#[tauri::command]
async fn join_server_by_input(
    input: String,
    username: String,
) -> Result<servers::JoinSessionResult, String> {
    let digits: String = input.chars().filter(|c| c.is_ascii_digit()).collect();
    let only_digits_or_dash = input.trim().chars().all(|c| c.is_ascii_digit() || c == '-' || c == ' ');
    if only_digits_or_dash && digits.len() == 6 {
        let cfg = servers::load_server_settings();
        servers::coord::connect_with_invite_code(&cfg, &digits, &username).await
    } else {
        servers::coord::connect_direct_address(&input).await
    }
}

#[tauri::command]
async fn list_shared_ips(player_username: Option<String>) -> Vec<servers::SharedServerIp> {
    let settings = servers::load_server_settings();
    servers::coord::list_shared_ips(&settings.coordination_url, player_username.as_deref()).await
}

#[tauri::command]
fn update_server_sharing(
    app: AppHandle,
    server_id: String,
    shared_players: Vec<String>,
    share_all_fugo: bool,
) -> Result<servers::ManagedServer, String> {
    servers::backends::update_server_sharing(&app, &server_id, shared_players, share_all_fugo)
}

#[tauri::command]
fn get_all_backend_capabilities() -> Vec<servers::BackendCapabilities> {
    use servers::{ServerBackend, ServerEngine, adapters::capabilities_for};
    vec![
        capabilities_for(&ServerBackend::Java, &ServerEngine::Vanilla),
        capabilities_for(&ServerBackend::Java, &ServerEngine::Paper),
        capabilities_for(&ServerBackend::Java, &ServerEngine::Pufferfish),
        capabilities_for(&ServerBackend::Java, &ServerEngine::Fabric),
        capabilities_for(&ServerBackend::Java, &ServerEngine::Forge),
        capabilities_for(&ServerBackend::Java, &ServerEngine::NeoForge),
        capabilities_for(&ServerBackend::Pumpkin, &ServerEngine::Pumpkin),
    ]
}

#[tauri::command]
fn duplicate_server(id: String) -> Result<servers::ManagedServer, String> {
    servers::duplicate_server(&id)
}

#[tauri::command]
fn import_server_directory(
    source_path: String,
    name_override: Option<String>,
) -> Result<servers::ManagedServer, String> {
    servers::import_server_directory(&source_path, name_override.as_deref())
}

#[tauri::command]
async fn restart_server(app: AppHandle, server_id: String) -> Result<(), String> {
    servers::backends::restart_server(app, server_id).await
}

#[tauri::command]
fn force_stop_server(app: AppHandle, server_id: String) -> Result<(), String> {
    servers::backends::force_stop_server(&app, &server_id)
}

#[tauri::command]
async fn update_server_software(
    app: AppHandle,
    server_id: String,
    target_engine: servers::ServerEngine,
    target_version: String,
) -> Result<servers::ManagedServer, String> {
    servers::backends::update_server_software(app, server_id, target_engine, target_version).await
}

#[tauri::command]
fn get_server_players(server_id: String) -> Result<servers::features::PlayerSnapshot, String> {
    servers::features::get_server_players(&server_id)
}

#[tauri::command]
async fn perform_player_action(
    server_id: String,
    username: String,
    action: String,
    reason: Option<String>,
) -> Result<(), String> {
    servers::features::perform_player_action(&server_id, &username, &action, reason.as_deref()).await
}

#[tauri::command]
fn list_server_worlds(server_id: String) -> Result<Vec<servers::features::ServerWorldInfo>, String> {
    servers::features::list_server_worlds(&server_id)
}

#[tauri::command]
fn set_active_server_world(server_id: String, folder: String) -> Result<(), String> {
    servers::features::set_active_server_world(&server_id, &folder)
}

#[tauri::command]
fn rename_server_world(
    server_id: String,
    old_folder: String,
    new_folder: String,
) -> Result<(), String> {
    servers::features::rename_server_world(&server_id, &old_folder, &new_folder)
}

#[tauri::command]
fn delete_server_world(server_id: String, folder: String) -> Result<(), String> {
    servers::features::delete_server_world(&server_id, &folder)
}

#[tauri::command]
fn import_server_world(
    server_id: String,
    source_path: String,
    world_name: Option<String>,
) -> Result<(), String> {
    servers::features::import_server_world(&server_id, &source_path, world_name.as_deref())
}

#[tauri::command]
fn export_server_world(server_id: String, folder: String, dest_zip: String) -> Result<(), String> {
    servers::features::export_server_world(&server_id, &folder, &dest_zip)
}

#[tauri::command]
fn list_server_addons(server_id: String) -> Result<Vec<servers::features::ServerAddon>, String> {
    servers::features::list_server_addons(&server_id)
}

#[tauri::command]
async fn search_server_addons(
    server_id: String,
    query: String,
) -> Result<Vec<servers::features::AddonSearchHit>, String> {
    servers::features::search_server_addons(&server_id, &query).await
}

#[tauri::command]
async fn install_server_addon(
    server_id: String,
    project_id: String,
) -> Result<servers::features::ServerAddon, String> {
    servers::features::install_server_addon(&server_id, &project_id).await
}

#[tauri::command]
fn toggle_server_addon(server_id: String, filename: String, enabled: bool) -> Result<(), String> {
    servers::features::toggle_server_addon(&server_id, &filename, enabled)
}

#[tauri::command]
fn delete_server_addon(server_id: String, filename: String) -> Result<(), String> {
    servers::features::delete_server_addon(&server_id, &filename)
}

#[tauri::command]
async fn update_server_addons(server_id: String) -> Result<u32, String> {
    servers::features::update_server_addons(&server_id).await
}

#[tauri::command]
fn list_server_config_files(server_id: String) -> Result<Vec<String>, String> {
    servers::features::list_server_config_files(&server_id)
}

#[tauri::command]
fn read_server_config_file(server_id: String, rel_path: String) -> Result<String, String> {
    servers::features::read_server_config_file(&server_id, &rel_path)
}

#[tauri::command]
fn save_server_config_file(
    server_id: String,
    rel_path: String,
    content: String,
) -> Result<(), String> {
    servers::features::save_server_config_file(&server_id, &rel_path, &content)
}

#[tauri::command]
fn list_server_backups(server_id: String) -> Result<Vec<servers::features::ServerBackup>, String> {
    servers::features::list_server_backups(&server_id)
}

#[tauri::command]
async fn create_server_backup(
    server_id: String,
    reason: Option<String>,
    world_only: Option<String>,
) -> Result<servers::features::ServerBackup, String> {
    let srv = servers::load_servers()
        .into_iter()
        .find(|s| s.id == server_id)
        .ok_or_else(|| "Server not found.".to_string())?;
    tokio::task::spawn_blocking(move || {
        servers::features::create_backup_internal(
            &srv,
            reason.as_deref().unwrap_or("manual"),
            world_only.as_deref(),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn verify_server_backup(server_id: String, backup_id: String) -> Result<bool, String> {
    servers::features::verify_server_backup(&server_id, &backup_id)
}

#[tauri::command]
async fn restore_server_backup(server_id: String, backup_id: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        servers::features::restore_server_backup(&server_id, &backup_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn export_server_backup(
    server_id: String,
    backup_id: String,
    dest_path: String,
) -> Result<(), String> {
    servers::features::export_server_backup(&server_id, &backup_id, &dest_path)
}

#[tauri::command]
fn delete_server_backup(server_id: String, backup_id: String) -> Result<(), String> {
    servers::features::delete_server_backup(&server_id, &backup_id)
}

#[tauri::command]
fn get_update_history(server_id: String) -> Result<Vec<servers::features::UpdateRecord>, String> {
    servers::features::get_update_history(&server_id)
}

#[tauri::command]
fn read_server_log_tail(server_id: String, max_lines: Option<usize>) -> Result<Vec<String>, String> {
    servers::features::read_server_log_tail(&server_id, max_lines.unwrap_or(150))
}

#[tauri::command]
fn kill_instance(instance_id: String) -> Result<(), String> {
    launcher_engine::kill_instance(&instance_id)
}

#[tauri::command]
async fn get_running_instances() -> Vec<String> {
    launcher_engine::get_running_instances()
}

#[tauri::command]
fn list_instance_mods(instance_id: String) -> Result<Vec<InstalledMod>, String> {
    instance_manager::list_instance_mods(&instance_id)
}

#[tauri::command]
fn toggle_instance_mod(instance_id: String, filename: String, enabled: bool) -> Result<(), String> {
    instance_manager::toggle_instance_mod(&instance_id, &filename, enabled)
}

#[tauri::command]
fn delete_instance_mod(instance_id: String, filename: String) -> Result<(), String> {
    instance_manager::delete_instance_mod(&instance_id, &filename)
}

#[tauri::command]
async fn search_modrinth(
    query: String,
    loader: Option<String>,
    game_version: Option<String>,
    limit: Option<u32>,
    project_type: Option<String>,
    sort: Option<String>,
) -> Result<ModrinthSearchResult, String> {
    modrinth::search_modrinth(&query, loader.as_deref(), game_version.as_deref(), limit, project_type.as_deref(), sort.as_deref()).await
}

#[tauri::command]
async fn install_modrinth_modpack(project_id: String, version_id: Option<String>) -> Result<Instance, String> {
    modrinth::install_modrinth_modpack(&project_id, version_id.as_deref()).await
}

#[tauri::command]
async fn lookup_player(username: String) -> Result<players::PlayerTextures, String> {
    players::lookup(&username).await
}

#[tauri::command]
async fn list_loader_versions(loader: String, game_version: String) -> Result<Vec<String>, String> {
    let client = mc::http();
    if mc::forge::is_installer_loader(&loader) {
        mc::forge::list_versions(&client, &loader, &game_version).await
    } else {
        mc::loader::list_versions(&client, &loader, &game_version).await
    }
}

#[tauri::command]
async fn download_modrinth_mod(
    instance_id: String,
    project_id: String,
    version_id: Option<String>,
) -> Result<InstalledMod, String> {
    modrinth::download_modrinth_mod(&instance_id, &project_id, version_id.as_deref()).await
}

#[tauri::command]
async fn update_instance_content(instance_id: String, subfolder: String) -> Result<ContentUpdateResult, String> {
    modrinth::update_instance_content(&instance_id, &subfolder).await
}

#[tauri::command]
fn set_active_skin(skin_url: Option<String>, preset: Option<String>, slim: Option<bool>) -> Result<(), String> {
    accounts::set_active_skin(skin_url, preset, slim.unwrap_or(false))
}

#[tauri::command]
fn set_active_cape(cape: Option<String>, cape_data: Option<String>) -> Result<(), String> {
    accounts::set_active_cape(cape, cape_data)
}

#[tauri::command]
async fn get_accounts() -> Vec<Account> {
    tokio::task::spawn_blocking(accounts::load_accounts)
        .await
        .unwrap_or_default()
}

#[tauri::command]
fn create_offline_account(
    username: String,
    skin: Option<String>,
    cape: Option<String>,
) -> Result<Account, String> {
    accounts::create_offline_account(&username, skin, cape)
}

#[tauri::command]
fn set_active_account(id: String) -> Result<(), String> {
    accounts::set_active_account(&id)
}

#[tauri::command]
fn delete_account(id: String) -> Result<(), String> {
    accounts::delete_account(&id)
}

#[tauri::command]
async fn microsoft_begin_login() -> Result<mc::microsoft::LoginPrompt, String> {
    mc::microsoft::begin(&mc::http()).await
}

#[tauri::command]
async fn microsoft_finish_login(prompt: mc::microsoft::LoginPrompt) -> Result<Account, String> {
    mc::microsoft::finish(&mc::http(), prompt).await
}

#[tauri::command]
fn microsoft_cancel_login() {
    mc::microsoft::cancel();
}

#[tauri::command]
async fn get_settings() -> LauncherSettings {
    tokio::task::spawn_blocking(settings::load_settings)
        .await
        .unwrap_or_else(|_| settings::load_settings())
}

#[tauri::command]
fn save_settings(settings: LauncherSettings) -> Result<(), String> {
    settings::save_settings(&settings)
}

#[tauri::command]
async fn get_system_info() -> SystemInfo {
    tokio::task::spawn_blocking(|| {
        let s = settings::load_settings();
        let bin_path = PathBuf::from(&s.horizon_binary_path);
        let res_path = PathBuf::from(&s.horizon_resources_path);

        SystemInfo {
            os: std::env::consts::OS.to_string(),
            total_memory_mb: platform::total_system_memory_mb().unwrap_or(0),
            has_nvidia_gpu: platform::has_nvidia_gpu(),
            horizon_ready: bin_path.exists() && res_path.exists(),
            horizon_binary_exists: bin_path.exists(),
            horizon_resources_exist: res_path.exists(),
            java_versions: mc::java::list_installed_javas(),
        }
    })
    .await
    .unwrap_or_else(|_| SystemInfo {
        os: std::env::consts::OS.to_string(),
        total_memory_mb: 0,
        has_nvidia_gpu: false,
        horizon_ready: false,
        horizon_binary_exists: false,
        horizon_resources_exist: false,
        java_versions: Vec::new(),
    })
}

#[tauri::command]
async fn get_last_launch_diagnostics() -> Option<diagnostics::LaunchTrace> {
    tokio::task::spawn_blocking(diagnostics::load_last_launch)
        .await
        .ok()
        .flatten()
}

#[tauri::command]
fn build_horizon(app: AppHandle) -> Result<(), String> {
    launcher_engine::build_horizon_engine(app)
}

#[tauri::command]
fn window_minimize(window: Window) -> Result<(), String> {
    window.minimize().map_err(|e| e.to_string())
}

#[tauri::command]
fn window_maximize(window: Window) -> Result<(), String> {
    if window.is_maximized().unwrap_or(false) {
        window.unmaximize().map_err(|e| e.to_string())
    } else {
        window.maximize().map_err(|e| e.to_string())
    }
}

#[tauri::command]
fn window_close(window: Window) -> Result<(), String> {
    window.close().map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    diagnostics::mark_backend_start();
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            use tauri::Manager;
            if let Ok(resources) = app.path().resource_dir() {
                mc::horizon::set_bundled_dir(resources.join("horizon"));
            }
            mc::horizon::spawn_updater(app.handle().clone());
            servers::backends::spawn_auto_start_servers(app.handle().clone());
            diagnostics::mark_backend_ready();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_instances,
            list_loader_versions,
            lookup_player,
            install_modrinth_modpack,
            create_instance,
            update_instance,
            delete_instance,
            open_instance_folder,
            duplicate_instance,
            list_instance_content,
            toggle_instance_content,
            delete_instance_content,
            pick_directory,
            pick_zip_file,
            import_instance_directory,
            import_instance_zip,
            launch_instance,
            launch_instance_to_server,
            get_servers,
            create_server,
            update_server,
            delete_server,
            open_server_folder,
            get_server_statuses,
            install_server,
            start_server,
            stop_server,
            send_server_command,
            list_server_versions,
            get_server_network_settings,
            save_server_network_settings,
            detect_tunnelers,
            start_server_tunneler,
            stop_server_tunneler,
            recheck_server_connectivity,
            approve_server_join,
            check_coordination_health,
            lookup_invite_code,
            join_server_by_code,
            join_server_by_input,
            list_shared_ips,
            update_server_sharing,
            get_all_backend_capabilities,
            duplicate_server,
            import_server_directory,
            restart_server,
            force_stop_server,
            update_server_software,
            get_server_players,
            perform_player_action,
            list_server_worlds,
            set_active_server_world,
            rename_server_world,
            delete_server_world,
            import_server_world,
            export_server_world,
            list_server_addons,
            search_server_addons,
            install_server_addon,
            toggle_server_addon,
            delete_server_addon,
            update_server_addons,
            list_server_config_files,
            read_server_config_file,
            save_server_config_file,
            list_server_backups,
            create_server_backup,
            verify_server_backup,
            restore_server_backup,
            export_server_backup,
            delete_server_backup,
            get_update_history,
            read_server_log_tail,
            kill_instance,
            get_running_instances,
            list_instance_mods,
            toggle_instance_mod,
            delete_instance_mod,
            search_modrinth,
            download_modrinth_mod,
            update_instance_content,
            get_accounts,
            create_offline_account,
            set_active_skin,
            set_active_cape,
            set_active_account,
            delete_account,
            microsoft_begin_login,
            microsoft_finish_login,
            microsoft_cancel_login,
            get_settings,
            save_settings,
            get_system_info,
            get_last_launch_diagnostics,
            build_horizon,
            mc::list_game_versions,
            window_minimize,
            window_maximize,
            window_close,
        ])
        .run(tauri::generate_context!())
        .expect("error while running fugo launcher");
}
