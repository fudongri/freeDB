//! 桌面端主模块：状态结构体、`DesktopApp::new` 与 `eframe::App::update` 主循环。
//!
//! 子模块分工：
//! - `tabs_render` / `chrome`：查询页、表页、侧边栏、标签栏等主界面渲染
//! - `grid` / `structure` / `table_view`：结果网格、表结构编辑、列宽/单元格展示
//! - `query_editor`：SQL 编辑器、语法高亮、查找替换
//! - `actions` / `exec`：UI 事件分发、后台任务轮询、SQL/DDL 执行
//! - `tabs` / `sidebar` / `sidebar_panels` / `files`：标签页、连接树、文件面板
//! - `ai` / `dialogs` / `style` / `sql_build` / `slow_query` / `explain` / `copy` / `generate`
//! - `tests`：单元测试（`#[cfg(test)]`）

use app_services::AppServices;
use ai_service::config::{AiConfig, AiModelStore, CLAUDE_BASE_URL, OPENAI_PRESETS};
use ai_service::AiProviderKind;
use egui_commonmark::{CommonMarkViewer, CommonMarkCache};
use i18n::{self, tr, Locale, get_locale, set_locale};
use metadata_cache::CachedEntry;
use core_domain::{
    ColumnDefinition, ConnectionProfile, ConnectionProfileInput, DatabaseKind, ExplorerNode,
    ExplorerNodeType, MongoValue, ProxyConfig, ProxyType, QueryCellValue, QueryExecution,
    QueryResult, SavedQueryEntry, SshAuthMethod, SshTunnelConfig, SslMode, TableDefinition, TableRef,
};
use regex::Regex;
const MOD_KEY: &str = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" };
use eframe::egui::{
    self, Align2, Color32, FontFamily, FontId, RichText, Stroke, TextEdit, TextFormat, Vec2,
};
use egui_extras::{Size, StripBuilder, TableBuilder};
use rfd::FileDialog;
use std::borrow::Cow;
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::{Duration, Instant};
use serde::{Deserialize, Serialize};
use tokio::runtime::Runtime;
use crate::autocomplete::{
    apply_autocomplete_suggestion, autocomplete_palette, needs_space_padding, render_autocomplete_popup, AutocompleteEngine, AutocompletePalette,
    AutocompleteState, AutocompleteSuggestion, AutocompleteUsageMemory, SchemaCache, SqlContext, SqlContextParser,
    SuggestionKind,
};
use crate::saved_query_tree::{QueryTreeNode, build_tree, conn_node_key, db_node_key};
mod tabs_render;
mod chrome;
mod dialogs;
mod files;
mod ai;
mod grid;
mod structure;
mod query_editor;
mod sidebar_panels;
mod style;
mod actions;
mod exec;
mod tabs;
mod sidebar;
mod explain;
mod sql_build;
mod table_view;
mod slow_query;
mod copy;
mod generate;
use grid::*;
use query_editor::*;
use style::*;
use explain::*;
use sql_build::*;
use table_view::*;

use crate::sql_text::{
    DEFAULT_QUERY_ROW_LIMIT, apply_default_row_limit, is_explain_query, is_query_statement,
    split_sql_statements, split_sql_statements_for, transform_explain_for_postgres,
};

struct AiSettingsForm {
    name: String,
    provider_type: AiSettingsProviderType,
    api_key: String,
    base_url: String,
    model: String,
    show_api_key: bool,
    test_status: Option<String>,
    save_status: Option<String>,
    /// 上一次保存是否失败（决定状态文字颜色）
    save_failed: bool,
}

#[derive(Clone, PartialEq, Eq)]
enum AiSettingsProviderType {
    OpenAI,
    Claude,
}

impl Default for AiSettingsForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            provider_type: AiSettingsProviderType::OpenAI,
            api_key: String::new(),
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt-5.6-sol".into(),
            show_api_key: false,
            test_status: None,
            save_status: None,
            save_failed: false,
        }
    }
}

struct ReleaseAsset {
    name: String,
    download_url: String,
    size: u64,
}

struct UpdateInfo {
    version: String,
    url: String,
    assets: Vec<ReleaseAsset>,
}

enum UpdateState {
    Available(UpdateInfo),
    Downloading { downloaded: u64, total: u64 },
    ReadyToApply { file_path: std::path::PathBuf },
    Error(String),
}

enum UpdateEvent {
    Progress { downloaded: u64, total: u64 },
    Done(Result<std::path::PathBuf, String>),
}

enum UpdateAction {
    StartDownload,
    Apply,
    Retry,
}

pub struct DesktopApp {
    runtime: Runtime,
    services: AppServices,
    connections: Vec<ConnectionProfile>,
    roots_by_connection: HashMap<String, Vec<ExplorerNode>>,
    children_by_node: HashMap<String, Vec<ExplorerNode>>,
    expanded_nodes: HashSet<String>,
    /// 已保存查询树展开状态（启动时从 ui_state 加载，供新建 tab 使用）
    saved_query_tree_collapsed: HashSet<String>,
    /// 已保存查询树自定义排序（启动时从 tree_order 表加载，供新建 tab 使用）
    saved_query_tree_order: HashMap<String, i32>,
    selected_tree_item: Option<String>,
    selected_connection: Option<String>,
    search_keyword: String,
    committed_search: String, // 搜索关键字（失焦确认，仅清空搜索框时清除）
    search_field_focused: bool, // 上一帧搜索框有焦点
    pre_search_expanded: Option<HashSet<String>>, // 搜索前的展开状态快照，用于搜索结束后恢复
    tabs: Vec<WorkspaceTab>,
    active_tab: usize,
    status_message: String,
    status_level: StatusLevel,
    sidebar_width: f32,
    /// 右侧文件面板折叠状态（跨会话持久化）
    files_panel_collapsed: bool,
    /// 右侧文件面板宽度（跨会话持久化）
    files_panel_width: f32,
    /// 文件面板的项目根目录（跨会话持久化）
    files_root: Option<std::path::PathBuf>,
    /// 文件面板当前选中的文件/目录
    files_selected: Option<std::path::PathBuf>,
    /// 文件面板展开的目录（绝对路径字符串）
    files_expanded: HashSet<String>,
    /// 目录 → 子项缓存（按需扫描）
    files_dir_children: HashMap<String, Vec<FilePanelEntry>>,
    /// 文件路径 → 连接/库绑定（跨会话持久化）
    file_bindings: HashMap<String, FileBinding>,
    /// 待处理的自动保存冲突
    file_conflict: Option<FileConflictState>,
    /// 上一帧活跃标签页（用于切页时冲刷文件自动保存）
    last_active_tab_for_flush: usize,
    /// 文件面板上次是否处于聚焦状态（用于聚焦时刷新）
    files_panel_focused: bool,
    /// 文件面板的复制剪贴板（仅记录本应用内复制的文件/目录）
    files_clipboard: Vec<std::path::PathBuf>,
    /// 新建 / 重命名对话框
    files_entry_dialog: Option<FilesEntryDialog>,
    /// 待确认删除的路径
    files_delete_confirm: Option<std::path::PathBuf>,
    /// 全局 DDL 面板默认展开状态（跨会话持久化），新打开的表信息页按此初始化
    ddl_panel_default_expanded: bool,
    is_connection_dialog_open: bool,
    editing_connection_id: Option<String>,
    connection_form: ConnectionFormState,
    use_dark_theme: bool,
    theme: ui_theme::Theme,
    dark_variant: ui_theme::DarkVariant,
    light_variant: ui_theme::LightVariant,
    zoom_factor: f32,
    icon_texture: Option<egui::TextureHandle>,
    pending_connection_tree: Vec<Receiver<ConnectionTreeLoadResult>>,
    /// 每个查询标签页各自的在途执行结果（按 tab id 隔离，互不阻塞）
    pending_query_executions: HashMap<String, Receiver<QueryExecutionLoadResult>>,
    pending_refresh_active_table: Option<bool>, // Some(true) = reload definition
    sidebar_has_focus: bool,
    /// 全局预消费的侧边栏按键（在 render_sidebar 之前消费，避免 TextEdit 抢占）
    sidebar_enter_pressed: bool,
    sidebar_esc_pressed: bool,
    sidebar_active_only: bool,                 // 仅显示活跃（已展开树）的连接
    sidebar_collapsed: bool,                   // 侧边栏折叠（跨会话持久化）
    active_connections: HashMap<String, HashSet<String>>, // 活跃连接 → 已打开的数据库 id 集合
    sidebar_drag_source: Option<String>,       // 正在被拖拽的连接 id
    sidebar_drag_y: f32,                       // 拖拽时鼠标 Y 坐标
    node_drag_source: Option<ExplorerNode>,    // 正在被拖拽的树节点（用于插入 SQL）
    pending_delete_confirmation: Option<PendingDeleteConfirmation>,
    pending_saved_query_dialog: Option<SavedQueryDialogState>,
    pending_saved_query_delete: Option<PendingSavedQueryDelete>,
    pending_batch_save: bool,
    pending_query_batch_save: bool,
    batch_save_error: Option<String>,
    batch_save_saving: bool,
    pending_batch_save_result: Vec<Receiver<BatchSaveResult>>,
    tab_drag_source: Option<usize>,
    tab_drag_target: Option<usize>,
    scroll_tabs_to_end: bool,
    is_scrolling_tabs: bool, // 跟踪是否正在拖动滚动条
    tab_scroll_offset: f32, // 标签栏滚动偏移量
    tab_back_stack: Vec<usize>,
    tab_forward_stack: Vec<usize>,
    database_cache: HashMap<String, Vec<String>>,
    pending_database_list: Vec<Receiver<DatabaseListResult>>,
    pending_table_preview: Vec<(String, Receiver<TablePreviewLoadResult>)>,
    pending_table_summary: Vec<(String, Receiver<TableSummaryLoadResult>)>,
    pending_schema_summary: Vec<(String, Receiver<SchemaSummaryLoadResult>)>,
    pending_routine_summary: Vec<(String, Receiver<TableSummaryLoadResult>)>,
    pending_routine_definition: HashMap<String, Receiver<RoutineDefinitionLoadResult>>,
    pending_ddl_load: HashMap<String, Receiver<DdlLoadResult>>,
    pending_file_load: Option<(String, Receiver<FileLoadResult>)>,
    /// 异步查询历史刷新结果接收器（未选连接时加载全部历史）
    pending_query_history: Option<(String, Receiver<QueryHistoryLoadResult>)>,
/// 全局单飞任务：同一时刻只允许一个（弹窗/下载/检查更新等），不参与多槽轮询。
    generate_data_receiver: Option<Receiver<GenerateDataEvent>>,
    generate_data_cancel: Option<Arc<AtomicBool>>,
    /// 发起生成数据的表标签页；结果只回填到它，避免切页后写错表
    generate_data_tab_id: Option<String>,
    pending_query_definition: Vec<Receiver<QueryDefinitionLoadResult>>,
    /// 编辑上下文的后台解析（EXECUTE 回查 / 残缺表名探测）
    pending_edit_context_resolve: Vec<Receiver<EditContextResolution>>,
    /// 查询结束后在后台刷新历史/收藏（避免 UI 线程同步读 SQLite）
    pending_query_library: Vec<(String, u64, Receiver<QueryLibrarySnapshot>)>,
    /// 保存查询的本地变更计数：后台快照只有在计数未变时才回填
    query_library_epoch: u64,
    /// 窗口重新获得焦点时的文件目录后台扫描
/// 全局单飞任务：同一时刻只允许一个（弹窗/下载/检查更新等），不参与多槽轮询。
    pending_files_scan: Option<Receiver<FilesScanResult>>,
    pending_query_edit_context: Option<QueryEditContextTrigger>,
    pending_autocomplete_columns: Vec<Receiver<AutocompleteColumnsLoadResult>>,
    /// 当前库字段后台预取：每批结果到达后写入 SchemaCache + 元数据缓存
    pending_column_prefetch: Vec<Receiver<ColumnPrefetchChunk>>,
    /// 已触发过字段预取的 (connection|database)，避免重复拉取
    prefetched_databases: HashSet<String>,
    pending_schema_load: Vec<Receiver<SchemaLoadResult>>,
    /// 已尝试过整库表清单加载的连接（避免每帧重复触发）
    schema_load_attempted: HashSet<String>,
    /// 持久化元数据缓存的后台加载结果（避免在 UI 线程上做 SQLite 读取 + JSON 解析）
    pending_metadata_cache_load: Vec<Receiver<(String, Vec<CachedEntry>)>>,
    /// 查询页单元格修改的后台保存结果
    pending_query_batch_save_result: Vec<Receiver<QueryBatchSaveResult>>,
    /// 表结构变更（ALTER TABLE 等）的后台执行结果：(tab_id, 结果)
    pending_structure_sql: Vec<(String, Receiver<Result<(), String>>)>,
    /// 表数据页写操作（新增/删除行）的后台执行结果
    pending_table_mutation: Vec<Receiver<TableMutationResult>>,
    schema_cache: SchemaCache,
    autocomplete_usage: AutocompleteUsageMemory,
    cache_loaded_connections: HashSet<String>,
    loading_autocomplete_columns: HashSet<String>,
    connection_test_result: Option<(bool, String)>,
/// 全局单飞任务：同一时刻只允许一个（弹窗/下载/检查更新等），不参与多槽轮询。
    pending_test_connection: Option<Receiver<(bool, String)>>,
    loading_connections: HashSet<String>,
    loading_nodes: HashSet<String>,
    sidebar_locate_node: Option<String>,   // pending 滚动目标节点 ID（⊕ 定位）
    pending_node_children: Vec<Receiver<NodeChildrenResult>>,
    ddl_input_dialog: Option<DdlInputDialog>,
    config_passphrase_dialog: Option<ConfigPassphraseDialog>,
    ddl_pending_delete: Option<DdlPendingDelete>,
    ddl_pending_action: Option<(String, DdlAction, Receiver<Result<(), String>>)>,
    pending_delete_connection: Option<(String, bool)>,
    tree_rename: Option<TreeRenameState>,
/// 全局单飞任务：同一时刻只允许一个（弹窗/下载/检查更新等），不参与多槽轮询。
    pending_create_table: Option<Receiver<Result<(), String>>>,
/// 全局单飞任务：同一时刻只允许一个（弹窗/下载/检查更新等），不参与多槽轮询。
    sql_dump_task: Option<SqlDumpTask>,
/// 全局单飞任务：同一时刻只允许一个（弹窗/下载/检查更新等），不参与多槽轮询。
    pending_update_check: Option<Receiver<Option<UpdateInfo>>>,
    update_state: Option<UpdateState>,
/// 全局单飞任务：同一时刻只允许一个（弹窗/下载/检查更新等），不参与多槽轮询。
    update_download_rx: Option<Receiver<UpdateEvent>>,
    update_dismissed: bool,
    last_update_check: Option<Instant>,
    is_shortcuts_open: bool,
    is_log_window_open: bool,
    is_scroll_speed_open: bool,
    is_recent_tabs_open: bool,
    recent_tabs: Vec<RecentTabEntry>,
    recent_tabs_popup_rect: Option<egui::Rect>,
    // 数据页筛选/排序历史（按表隔离）
    filter_history: HashMap<String, Vec<TableFilterHistoryEntry>>,
    sort_history: HashMap<String, Vec<TableSortHistoryEntry>>,
    is_filter_history_open: bool,
    is_sort_history_open: bool,
    filter_history_popup_rect: Option<egui::Rect>,
    sort_history_popup_rect: Option<egui::Rect>,
    scroll_speed: f32,
    log_buffer: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    menu_event_rx: Option<Receiver<muda::MenuEvent>>,
    native_menu: Option<muda::Menu>,
    native_menu_initialized: bool,
    // 菜单项引用，用于切换语言后动态更新标签
    menu_file: Option<muda::Submenu>,
    menu_view: Option<muda::Submenu>,
    menu_settings: Option<muda::Submenu>,
    menu_tools: Option<muda::Submenu>,
    menu_slow_query: Option<muda::MenuItem>,
    menu_shortcuts: Option<muda::MenuItem>,
    menu_log: Option<muda::MenuItem>,
    menu_lang: Option<muda::MenuItem>,
    menu_scroll_speed: Option<muda::MenuItem>,
    menu_theme: Option<muda::Submenu>,
    menu_tab_back: Option<muda::MenuItem>,
    menu_tab_forward: Option<muda::MenuItem>,
    menu_recent_tabs: Option<muda::MenuItem>,
    menu_ai: Option<muda::Submenu>,
    menu_ai_settings: Option<muda::MenuItem>,
    menu_new_connection: Option<muda::MenuItem>,
    menu_new_query: Option<muda::MenuItem>,
    menu_import: Option<muda::MenuItem>,
    menu_export: Option<muda::MenuItem>,
    menu_about: Option<muda::PredefinedMenuItem>,
    menu_quit: Option<muda::PredefinedMenuItem>,
    is_ai_settings_open: bool,
    ai_model_store: AiModelStore,
    ai_settings_form: AiSettingsForm,
    ai_settings_editing_index: usize,
/// 全局单飞任务：同一时刻只允许一个（弹窗/下载/检查更新等），不参与多槽轮询。
    pending_ai_test: Option<Receiver<Result<String, ai_service::AiError>>>,
    locale: Locale,
    /// 帧计数器：延迟最大化到窗口完全显示后执行
    frame_count: usize,
    /// 上次打印缓存大小统计的时间，用于定时诊断内存增长
    last_cache_stats_log: Option<std::time::Instant>,
}

struct SchemaLoadResult {
    connection_id: String,
    tables: Result<Vec<ExplorerNode>, String>,
}

struct AutocompleteColumnsLoadResult {
    load_key: String,
    table_ref: TableRef,
    definition: Result<TableDefinition, String>,
}

/// 当前库字段后台预取的一批结果
struct ColumnPrefetchChunk {
    connection_id: String,
    entries: Vec<(TableRef, Result<TableDefinition, String>)>,
}

/// 查询页单元格批量保存的后台执行结果
struct QueryBatchSaveResult {
    tab_id: String,
    success: usize,
    error: Option<String>,
    source_sql: String,
}

/// 表数据页写操作（新增/删除行）成功后的界面收尾动作
#[derive(Clone, Copy, PartialEq, Eq)]
enum TableMutationFollowUp {
    None,
    InsertRow,
    DeleteRows,
}

/// 表数据页写操作的后台执行结果
struct TableMutationResult {
    tab_id: String,
    success_message: String,
    affected: u64,
    follow_up: TableMutationFollowUp,
    error: Option<String>,
}

/// 文件面板目录后台扫描结果
struct FilesScanResult {
    /// (目录 key, 子项)
    entries: Vec<(String, Vec<FilePanelEntry>)>,
    /// 仍然存在的目录 key（用于清理已消失的展开项）
    existing: HashSet<String>,
}

/// 右侧文件面板中的一项（目录或 .sql 文件）
#[derive(Clone)]
struct FilePanelEntry {
    path: std::path::PathBuf,
    name: String,
    is_dir: bool,
}

/// 文件 → 连接/库 的绑定（按文件路径持久化）
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct FileBinding {
    connection_id: Option<String>,
    database: Option<String>,
}

/// 自动保存时发现磁盘被外部修改：等待用户选择覆盖还是重新加载
#[derive(Clone)]
struct FileConflictState {
    tab_id: String,
    path: std::path::PathBuf,
}

/// 文件面板当前帧需要显示的一行（目录树按展开状态摊平）
struct FilePanelRow {
    path: std::path::PathBuf,
    name: String,
    is_dir: bool,
    depth: usize,
    expanded: bool,
}

/// 文件面板工具栏触发的动作（延迟到面板渲染结束后执行）
enum FilesPanelAction {
    PickRoot,
    Refresh,
    Collapse,
}

/// 文件面板的新建 / 重命名对话框状态
#[derive(Clone)]
struct FilesEntryDialog {
    kind: FilesEntryDialogKind,
    name: String,
    error: Option<String>,
    focus_requested: bool,
}

#[derive(Clone)]
enum FilesEntryDialogKind {
    NewFolder { parent: std::path::PathBuf },
    NewFile { parent: std::path::PathBuf },
    Rename { path: std::path::PathBuf },
}

struct ConnectionTreeLoadResult {
    connection_id: String,
    result: Result<Vec<ExplorerNode>, String>,
}

struct NodeChildrenResult {
    node_id: String,
    result: Result<Vec<ExplorerNode>, String>,
}

struct DatabaseListResult {
    connection_id: String,
    databases: Result<Vec<String>, String>,
    roots: Result<Vec<core_domain::ExplorerNode>, String>,
}

struct QueryExecutionLoadResult {
    tab_id: String,
    connection_id: String,
    sql: String,
    statement: String,
    result: Result<QueryResult, String>,
    is_last: bool,
    is_explain: bool,
    /// 该结果是否由用户「停止」产生（取消不是失败，不标红）
    cancelled: bool,
}

struct BatchSaveResult {
    tab_id: String,
    success_count: usize,
    error: Option<String>,
}

struct BatchSaveData {
    changes_by_row: std::collections::HashMap<usize, Vec<(String, PendingCellChange)>>,
    database_kind: DatabaseKind,
    table: TableRef,
    definition: Option<TableDefinition>,
    rows: Vec<BTreeMap<String, QueryCellValue>>,
    mongo_types: std::collections::HashMap<(usize, String), MongoValue>,
    /// 发起保存的表标签页，结果只回填到它
    tab_id: String,
}

struct TablePreviewLoadResult {
    tab_id: String,
    table_name: String,
    definition: Option<Result<TableDefinition, String>>,
    preview: Result<QueryResult, String>,
    /// If true, the caller wanted definition reloaded (clears error on success)
    reloaded_definition: bool,
}

/// 转储后台事件：进度或最终结果。
enum SqlDumpEvent {
    Progress(app_services::DumpProgress),
    Done(Result<(), String>),
}

struct SqlDumpTask {
    receiver: Receiver<SqlDumpEvent>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    progress: app_services::DumpProgress,
    started: std::time::Instant,
    path: std::path::PathBuf,
}

struct TableSummaryLoadResult {
    tab_id: String,
    result: Result<Vec<driver_api::TableSummary>, String>,
}

/// 表信息页 DDL 面板异步加载结果
struct DdlLoadResult {
    tab_id: String,
    result: Result<String, String>,
}

struct SchemaSummaryLoadResult {
    tab_id: String,
    result: Result<Vec<driver_api::SchemaSummary>, String>,
}

struct RoutineDefinitionLoadResult {
    tab_id: String,
    result: Result<core_domain::RoutineDefinition, String>,
}

#[derive(Clone, PartialEq)]
enum SummaryFilter { Tables, Views, Procedures, Functions }

/// DDL 面板当前展示的目标对象
#[derive(Clone)]
enum DdlTarget {
    Table(ExplorerNode),
    Routine(ExplorerNode),
}

#[derive(Clone)]
struct TableSummaryTabState {
    id: String,
    title: String,
    connection_id: String,
    database: String,
    schema: Option<String>,
    database_kind: DatabaseKind,
    loading: bool,
    table_summaries: Vec<driver_api::TableSummary>,
    selected_indices: HashSet<usize>,
    sort_column: Option<usize>,
    sort_ascending: bool,
    search_filter: String,
    filter: SummaryFilter,
    routines_loaded: bool,
    routine_summaries: Vec<driver_api::TableSummary>,
    needs_reload: bool,
    pending_open_table: Option<usize>, // 行索引，双击时设置
    pending_select_table: Option<(String, SummaryFilter)>, // 侧边栏"查看定义"打开后待选中的对象名 + 期望筛选标签
    pending_scroll_row: Option<usize>, // 待滚动到该行（cached_sorted_indices 中的位置，消费后清除）
    pending_actions: Vec<SummaryContextAction>,
    col_widths: Vec<f32>,
    resize_drag: Option<(usize, f32)>,
    renaming_row: Option<usize>,
    rename_edit: String,
    rename_focus_requested: bool,
    pending_stats: HashSet<String>,
    stats_loading: bool,
    stats_sender: Option<mpsc::Sender<(String, Result<Option<(Option<i64>, Option<i64>, Option<i64>, Option<i64>)>, String>)>>,
    stats_receiver: Option<Arc<std::sync::Mutex<mpsc::Receiver<(String, Result<Option<(Option<i64>, Option<i64>, Option<i64>, Option<i64>)>, String>)>>>>,
    // 缓存：避免每帧重复过滤/排序
    cached_sorted_indices: Vec<usize>,
    cached_filter: String,
    cached_sort_col: Option<usize>,
    cached_sort_asc: bool,
    cached_data_len: usize,
    cached_summary_filter: SummaryFilter,
    // 右侧 DDL 面板状态
    ddl_panel_visible: bool,
    ddl_panel_width: f32,
    ddl_loading: bool,
    ddl_target: Option<DdlTarget>,
    ddl_text: Option<String>,
    ddl_error: Option<String>,
}

#[derive(Clone)]
struct SchemaSummaryTabState {
    id: String,
    title: String,
    connection_id: String,
    database: String,
    database_kind: DatabaseKind,
    loading: bool,
    schemas: Vec<driver_api::SchemaSummary>,
    selected_indices: HashSet<usize>,
    sort_column: Option<usize>,
    sort_ascending: bool,
    search_filter: String,
    needs_reload: bool,
    pending_actions: Vec<SchemaContextAction>,
    col_widths: Vec<f32>,
    resize_drag: Option<(usize, f32)>,
    // 缓存
    cached_sorted_indices: Vec<usize>,
    cached_filter: String,
    cached_sort_col: Option<usize>,
    cached_sort_asc: bool,
    cached_data_len: usize,
}

#[derive(Clone)]
enum SchemaContextAction {
    OpenTableSummary { connection_id: String, database: String, schema: String, db_label: String },
}

#[derive(Clone)]
enum SummaryContextAction {
    OpenTable { node: ExplorerNode, load_data: bool, force_new_tab: bool },
    NewQuery { connection_id: String, database: Option<String>, sql: String },
    TriggerSqlDump { connection_id: String, database: Option<String>, schema: Option<String>, table: String, is_view: bool, kind: DatabaseKind, include_data: bool },
    CopyTable { node: ExplorerNode, include_data: bool },
    DdlDelete(DdlPendingDelete),
    RenameTable { connection_id: String, database: String, schema: Option<String>, old_name: String, new_name: String, is_view: bool, kind: DatabaseKind },
    NewTable { connection_id: String, database: String, schema: Option<String> },
    Reload,
    ShowDdl { node: ExplorerNode },
    LoadCollectionStats { connection_id: String, database: String, collections: Vec<String> },
    LoadRoutines,
}

#[derive(Clone)]
enum WorkspaceTab {
    Query(QueryTabState),
    Table(TableTabState),
    CreateTable(CreateTableState),
    TableSummary(TableSummaryTabState),
    SchemaSummary(SchemaSummaryTabState),
    Routine(RoutineTabState),
    Dashboard,
    SlowQuery(SlowQueryTabState),
}

impl WorkspaceTab {
    fn tab_id(&self) -> Option<&str> {
        match self {
            Self::Query(t) => Some(&t.id),
            Self::Table(t) => Some(&t.id),
            Self::CreateTable(t) => Some(&t.id),
            Self::TableSummary(t) => Some(&t.id),
            Self::SchemaSummary(t) => Some(&t.id),
            Self::Routine(t) => Some(&t.id),
            Self::SlowQuery(t) => Some(&t.id),
            Self::Dashboard => None,
        }
    }

    /// 估算标签页占用的字节数（查询结果/历史/预览等，粗略求和，诊断用）
    fn estimated_bytes(&self) -> usize {
        match self {
            Self::Query(t) => {
                t.result.as_ref().map(|r| query_result_bytes(r)).unwrap_or(0)
                    + t.multi_results.iter().flatten().map(query_result_bytes).sum::<usize>()
                    + t.history.iter().map(|(c, s, _, _, _)| c.len() + s.len()).sum::<usize>()
                    + t.saved_queries.iter().map(|q| q.title.len() + q.sql_text.len()).sum::<usize>()
                    + t.sql.len()
                    + t.messages.iter().map(|m| m.len()).sum::<usize>()
            }
            Self::Table(t) => {
                t.preview.as_ref().map(|r| query_result_bytes(r)).unwrap_or(0)
                    + t.definition.as_ref().map(|d| {
                        d.columns.iter().map(|c| c.name.len() + c.data_type.len()).sum::<usize>()
                    }).unwrap_or(0)
            }
            Self::SlowQuery(t) => {
                t.raw_entries.as_ref().map(|e| e.len()).unwrap_or(0) * 512
            }
            _ => 0,
        }
    }
}

/// 估算 QueryResult 占用字节数（行数 × 每行文本长度 + 列名，粗略求和，诊断用）
fn query_result_bytes(result: &QueryResult) -> usize {
    let columns: usize = result.columns.iter().map(|c| c.len()).sum();
    let rows: usize = result.rows.iter().map(|row| {
        row.values().map(|v| {
            match v {
                QueryCellValue::Null => 0,
                QueryCellValue::Text(s) => s.len(),
                QueryCellValue::Bytes(bytes) => bytes.len(),
            }
        }).sum::<usize>()
    }).sum();
    columns + rows
}

/// 慢查询分析标签页状态
#[derive(Clone)]
struct SlowQueryTabState {
    /// 标签页稳定 id（后台解析结果按它回填，避免切页后写错）
    id: String,
    /// 聚合统计结果
    aggregated_stats: Vec<slowlog_parser::FingerprintStats>,
    /// 原始日志条目
    raw_entries: Option<Vec<slowlog_parser::SlowQueryEntry>>,
    /// 当前排序方式
    sort_by: slowlog_parser::SortBy,
    /// 当前是否升序（表头点击排序时切换）
    sort_ascending: bool,
    /// 原始日志当前排序字段
    raw_sort_key: Option<RawEntrySortKey>,
    /// 原始日志当前是否升序
    raw_sort_ascending: bool,
    /// 原始日志排序后的行索引缓存（避免每帧全量排序）
    raw_sorted_indices: Vec<usize>,
    /// 底部活动子面板
    active_bottom_tab: SlowQueryBottomTab,
    /// 当前选中的聚合行索引
    selected_agg_index: Option<usize>,
    /// 执行语句预览浮层当前悬停的行索引
    preview_agg_index: Option<usize>,
    /// 执行语句预览浮层锚定单元格的屏幕矩形
    preview_agg_cell_rect: Option<egui::Rect>,
    /// 错误消息
    error_message: Option<String>,
    /// 已解析文件路径（用于显示）
    loaded_file_path: Option<String>,
    /// 是否正在加载文件
    loading_file: bool,
}

impl Default for SlowQueryTabState {
    fn default() -> Self {
        Self {
            id: format!("slowquery-{}", uuid::Uuid::new_v4()),
            aggregated_stats: Vec::new(),
            raw_entries: None,
            sort_by: slowlog_parser::SortBy::TotalTime,
            sort_ascending: false,
            raw_sort_key: None,
            raw_sort_ascending: false,
            raw_sorted_indices: Vec::new(),
            active_bottom_tab: SlowQueryBottomTab::Aggregated,
            selected_agg_index: None,
            preview_agg_index: None,
            preview_agg_cell_rect: None,
            error_message: None,
            loaded_file_path: None,
            loading_file: false,
        }
    }
}

/// 慢查询分析底部子面板
#[derive(Clone, Copy, PartialEq, Eq)]
enum SlowQueryBottomTab {
    Aggregated,
    RawEntries,
}

/// 原始日志条目排序字段
#[derive(Clone, Copy, PartialEq, Eq)]
enum RawEntrySortKey {
    StatementType,
    Timestamp,
    QueryTime,
    LockTime,
    RowsSent,
    RowsExamined,
    Database,
    User,
    Host,
}

impl SlowQueryBottomTab {
    fn label(self) -> &'static str {
        match self {
            Self::Aggregated => tr!("聚合统计"),
            Self::RawEntries => tr!("原始日志条目"),
        }
    }
}

type FileLoadResult = Result<(Vec<slowlog_parser::FingerprintStats>, Vec<slowlog_parser::SlowQueryEntry>, std::path::PathBuf), String>;
/// 查询历史异步加载结果：connection_id + 历史列表
type QueryHistoryLoadResult = (String, Vec<(String, String, chrono::DateTime<chrono::Utc>, u128, bool)>);

const MAX_RECENT_TABS: usize = 50;
/// 慢日志单次分析的文件上限（超过则拒绝，避免整文件读入后 OOM）
const MAX_SLOW_LOG_BYTES: u64 = 512 * 1024 * 1024;
const MAX_FILTER_SORT_HISTORY: usize = 20;
const MAX_AI_CONVERSATION_LEN: usize = 50;
const MAX_DISPLAY_TEXT_LEN: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
enum RecentTabEntry {
    Query { connection_id: Option<String>, database: Option<String>, title: String, sql: String, #[serde(default)] saved_query_id: Option<String>, #[serde(default)] recorded_at: Option<chrono::DateTime<chrono::Utc>> },
    Table { connection_id: String, database: Option<String>, schema: Option<String>, table_name: String, is_view: bool, #[serde(default)] recorded_at: Option<chrono::DateTime<chrono::Utc>> },
    CreateTable { connection_id: String, database: String, schema: Option<String>, #[serde(default)] recorded_at: Option<chrono::DateTime<chrono::Utc>> },
    TableSummary { connection_id: String, database: String, schema: Option<String>, title: String, #[serde(default)] recorded_at: Option<chrono::DateTime<chrono::Utc>> },
    SchemaSummary { connection_id: String, database: String, title: String, #[serde(default)] recorded_at: Option<chrono::DateTime<chrono::Utc>> },
    Routine { connection_id: String, database: Option<String>, schema: Option<String>, name: String, is_procedure: bool, #[serde(default)] recorded_at: Option<chrono::DateTime<chrono::Utc>> },
}

/// 一条筛选历史记录（按表隔离）
#[derive(Debug, Clone, Serialize, Deserialize)]
struct TableFilterHistoryEntry {
    connection_id: String,
    database: Option<String>,
    schema: Option<String>,
    table: String,
    state: TableFilterState,
    recorded_at: chrono::DateTime<chrono::Utc>,
}

/// 一条排序历史记录（按表隔离）
#[derive(Debug, Clone, Serialize, Deserialize)]
struct TableSortHistoryEntry {
    connection_id: String,
    database: Option<String>,
    schema: Option<String>,
    table: String,
    state: TableSortState,
    recorded_at: chrono::DateTime<chrono::Utc>,
}

/// 表维度 key，用于在 HashMap 中按表隔离历史
fn table_history_key(connection_id: &str, database: &Option<String>, schema: &Option<String>, table: &str) -> String {
    format!(
        "{}|{}|{}|{}",
        connection_id,
        database.as_deref().unwrap_or(""),
        schema.as_deref().unwrap_or(""),
        table
    )
}

/// AI 模型密钥在加密库中的键：使用模型稳定 id，不用数组下标。
fn ai_api_key_id(model_id: &str) -> String {
    format!("freedb_ai_api_key_{model_id}")
}

/// 导入配置后的状态栏文案（有查询因缺少归属连接被跳过时给出提示）。
fn import_result_message(result: &app_services::ImportResult) -> String {
    if result.skipped_queries > 0 {
        tr!(
            "导入成功：新增 {} 个连接，{} 条查询，{} 条查询因缺少归属连接被跳过",
            result.connections_added,
            result.queries_added,
            result.skipped_queries
        )
    } else {
        tr!(
            "导入成功：新增 {} 个连接，{} 条查询",
            result.connections_added,
            result.queries_added
        )
    }
}

/// 默认「查询」标签页的标题；旧数据可能由中文或英文界面创建，两种都要认。
fn is_default_query_title(title: &str) -> bool {
    title == "查询" || title == "Query"
}

fn recent_entry_from_tab(tab: &WorkspaceTab) -> Option<RecentTabEntry> {
    match tab {
        WorkspaceTab::Query(t) if !t.sql.trim().is_empty() => Some(RecentTabEntry::Query {
            connection_id: t.connection_id.clone(),
            database: t.database.clone(),
            title: t.title.clone(),
            sql: t.sql.clone(),
            saved_query_id: t.selected_saved_query_id.clone(),
            recorded_at: Some(chrono::Utc::now()),
        }),
        WorkspaceTab::Table(t) => Some(RecentTabEntry::Table {
            connection_id: t.table.connection_id.clone(),
            database: t.table.database.clone(),
            schema: t.table.schema.clone(),
            table_name: t.table.table.clone(),
            is_view: t.table.is_view,
            recorded_at: Some(chrono::Utc::now()),
        }),
        WorkspaceTab::CreateTable(t) => Some(RecentTabEntry::CreateTable {
            connection_id: t.connection_id.clone(),
            database: t.database.clone(),
            schema: t.schema.clone(),
            recorded_at: Some(chrono::Utc::now()),
        }),
        WorkspaceTab::TableSummary(t) => Some(RecentTabEntry::TableSummary {
            connection_id: t.connection_id.clone(),
            database: t.database.clone(),
            schema: t.schema.clone(),
            title: t.title.clone(),
            recorded_at: Some(chrono::Utc::now()),
        }),
        WorkspaceTab::SchemaSummary(t) => Some(RecentTabEntry::SchemaSummary {
            connection_id: t.connection_id.clone(),
            database: t.database.clone(),
            title: t.title.clone(),
            recorded_at: Some(chrono::Utc::now()),
        }),
        WorkspaceTab::Routine(t) => Some(RecentTabEntry::Routine {
            connection_id: t.routine.connection_id.clone(),
            database: t.routine.database.clone(),
            schema: t.routine.schema.clone(),
            name: t.routine.name.clone(),
            is_procedure: t.routine.is_procedure,
            recorded_at: Some(chrono::Utc::now()),
        }),
        WorkspaceTab::Dashboard => None,
        WorkspaceTab::SlowQuery(_) => None,
        _ => None,
    }
}

fn recent_tab_matches(a: &RecentTabEntry, b: &RecentTabEntry) -> bool {
    match (a, b) {
        (RecentTabEntry::Query { connection_id: a_conn, database: a_db, title: _a_title, saved_query_id: a_sqid, sql: a_sql, .. },
         RecentTabEntry::Query { connection_id: b_conn, database: b_db, title: _b_title, saved_query_id: b_sqid, sql: b_sql, .. }) =>
            if a_sqid.is_some() { a_sqid == b_sqid }
            else { a_conn == b_conn && a_db == b_db && a_sql == b_sql },
        (RecentTabEntry::Table { connection_id: a_conn, database: a_db, schema: a_schema, table_name: a_tbl, .. },
         RecentTabEntry::Table { connection_id: b_conn, database: b_db, schema: b_schema, table_name: b_tbl, .. }) =>
            a_conn == b_conn && a_db == b_db && a_schema == b_schema && a_tbl == b_tbl,
        (RecentTabEntry::CreateTable { connection_id: a_conn, database: a_db, schema: a_schema, .. },
         RecentTabEntry::CreateTable { connection_id: b_conn, database: b_db, schema: b_schema, .. }) =>
            a_conn == b_conn && a_db == b_db && a_schema == b_schema,
        (RecentTabEntry::TableSummary { connection_id: a_conn, database: a_db, schema: a_schema, .. },
         RecentTabEntry::TableSummary { connection_id: b_conn, database: b_db, schema: b_schema, .. }) =>
            a_conn == b_conn && a_db == b_db && a_schema == b_schema,
        (RecentTabEntry::SchemaSummary { connection_id: a_conn, database: a_db, .. },
         RecentTabEntry::SchemaSummary { connection_id: b_conn, database: b_db, .. }) =>
            a_conn == b_conn && a_db == b_db,
        (RecentTabEntry::Routine { connection_id: a_conn, database: a_db, schema: a_schema, name: a_name, .. },
         RecentTabEntry::Routine { connection_id: b_conn, database: b_db, schema: b_schema, name: b_name, .. }) =>
            a_conn == b_conn && a_db == b_db && a_schema == b_schema && a_name == b_name,
        _ => false,
    }
}

#[derive(Clone, PartialEq)]
enum CreateTableView {
    Columns,
    Indexes,
    Preview,
}

#[derive(Clone)]
struct CreateTableState {
    id: String,
    connection_id: String,
    database: String,
    schema: Option<String>,
    database_kind: DatabaseKind,
    table_name: String,
    engine: String,
    charset: String,
    table_comment: String,
    columns: Vec<EditableColumn>,
    selected_column_index: Option<usize>,
    pending_indexes: Vec<PendingIndex>,
    add_index_dialog_open: bool,
    add_index_needs_focus: bool,
    new_index_name: String,
    new_index_columns: Vec<usize>,
    new_index_unique: bool,
    new_index_kind: String,
    new_index_method: String,
    active_view: CreateTableView,
    error: Option<String>,
    needs_focus: bool,
    loading: bool,
    index_col_widths: Vec<f32>,
    index_resize_drag: Option<(usize, f32)>,
}

/// Alt+drag column block selection: a rectangular region spanning
/// multiple rows at the same character-column range.
#[derive(Clone, Debug)]
struct ColumnBlockSelection {
    /// Character index where the drag started.
    start_index: usize,
    /// Character index where the drag ended.
    end_index: usize,
    /// The column-offset in pixels from the editor left edge (used for visual rendering).
    col_start_x: f32,
    /// The column-offset in pixels from the editor left edge (used for visual rendering).
    col_end_x: f32,
    /// Starting line number (0-based).
    start_line: usize,
    /// Ending line number (0-based).
    end_line: usize,
}

/// State for Option+drag multi-cursor generation.
/// On Option+drag, cursors are generated on each row between start_line and current_line.
#[derive(Clone, Debug)]
struct OptionDragStart {
    /// The cursor at the start of the drag.
    ccursor: egui::text::CCursor,
    /// Row index at drag start.
    start_line: usize,
    /// Pixel x offset at drag start (keeps column alignment).
    x: f32,
}

/// 单个查询结果页的选区状态（行选中、列选中、矩形选区）
#[derive(Clone, Default)]
struct QueryResultSelectionState {
    selected_columns: BTreeSet<usize>,
    /// Shift 连选列的锚点列索引
    column_selection_anchor: Option<usize>,
    selected_result_rows: BTreeSet<usize>,
    selected_result_row: Option<usize>,
    selection_anchor_row: Option<usize>,
    cell_selection_anchor: Option<(usize, usize)>,
    cell_selection_current: Option<(usize, usize)>,
    cell_selection_typing: bool,
    cell_selection_input: String,
    cell_selection_focus_requested: bool,
    cell_selection_is_null: bool,
    cell_selection_auto_scroll_y: f32,
    cell_selection_drag_started: bool,
}

/// AI 对话中的角色
#[derive(Clone, PartialEq)]
enum AiRole {
    User,
    Assistant,
}

/// AI 对话中的一条消息
#[derive(Clone)]
struct AiMessage {
    role: AiRole,
    content: String,
    /// 真正发给模型的内容（工具栏动作的内部提示词）；None 时使用 content
    api_content: Option<String>,
    /// 思考模式模型的推理内容，仅内部保存用于下一轮回传
    reasoning: String,
}

/// 已保存查询拖拽目标位置
#[derive(Clone)]
enum DropTarget {
    /// 落入连接节点 → 归属该连接，database 置空（无库平铺）
    Connection(String),
    /// 落入库节点 → 归属到该库
    Database(String, String), // (连接 id, 库名)
    /// 落入查询行 → 同分组内重排。insert_after=false 插到该行之前，true 插到该行之后
    QueryBefore { connection_id: String, database: Option<String>, before_id: Option<String>, insert_after: bool },
    /// 一级排序：连接节点行间插入。before_conn_id=None 表示插到末尾
    ConnBefore { before_conn_id: Option<String>, insert_after: bool },
    /// 二级排序：同连接内 level-2 节点（库/无库查询）行间插入。before_key 为节点 key（db:<cid>/<db> 或 query:<qid>）
    SiblingBefore { connection_id: String, before_key: Option<String>, insert_after: bool },
}

/// 已保存查询拖拽源：区分查询行与一级/二级节点拖拽
#[derive(Clone)]
enum SavedQueryDragSource {
    /// 查询行拖拽：(查询 id, 标题)
    Query(String, String),
    /// 连接节点拖拽：连接 id
    Conn(String),
    /// 库节点拖拽：(连接 id, 库名)
    Db(String, String),
}

struct QueryTabState {
    id: String,
    title: String,
    connection_id: Option<String>,
    database: Option<String>,
    /// 当前连接方言，用于高亮/折叠等语法相关渲染
    database_kind: DatabaseKind,
    /// 上次计算折叠候选时使用的方言（方言变化也要重算）
    fold_candidates_kind: DatabaseKind,
    sql: String,
    /// 从右侧文件面板打开时对应的磁盘文件；None 表示普通查询页
    file_path: Option<std::path::PathBuf>,
    /// 上次与磁盘同步的内容（判断是否有未保存修改）
    file_saved_text: Option<String>,
    /// 上次读写磁盘时的修改时间（外部修改冲突检测）
    file_disk_mtime: Option<std::time::SystemTime>,
    /// 首次检测到未保存修改的时间（自动保存防抖）
    file_dirty_since: Option<std::time::Instant>,
    cursor_range: Option<egui::text::CCursorRange>,
    /// Alt+drag column block selection (rectangular text selection across rows).
    column_block: Option<ColumnBlockSelection>,
    /// Multi-cursor editing: additional cursor positions added via Option+click.
    /// Edits at the primary cursor are replicated to all extra cursors.
    extra_cursors: Vec<egui::text::CCursorRange>,
    /// Option+drag multi-cursor state: the starting cursor where drag began.
    /// When dragging, cursors are generated from start_line to current_line.
    option_drag_start: Option<OptionDragStart>,
    result: Option<QueryResult>,
    history: Vec<(String, String, chrono::DateTime<chrono::Utc>, u128, bool)>,  // (connection_id, sql_text, executed_at, elapsed_ms, success)
    saved_queries: Vec<SavedQueryEntry>,
    all_saved_queries: Vec<SavedQueryEntry>,
    messages: Vec<String>,
    error: Option<String>,
    active_bottom_tab: QueryBottomTab,
    last_executed_sql: Option<String>,
    /// 产生当前结果集的完整执行批次（多语句时用于刷新原样重跑）
    last_execute_batch: Option<String>,
    result_sort: TableSortState,
    /// 每个结果页独立的选区状态（行选中、列选中、矩形选区）
    result_selections: Vec<QueryResultSelectionState>,
    column_order: Vec<String>,
    column_drag: Option<TableColumnDragState>,
    result_column_widths: Option<Vec<f32>>,
    result_column_resize_drag: Option<(usize, f32)>,
    result_row_number_width: f32,
    result_row_num_resize_drag: Option<f32>,
    /// 各结果页的数据；**当前展示的那一页为 `None`**，其数据在 `result` 中，
    /// 避免同一结果同时存两份（切换结果页时做一次移动）。
    multi_results: Vec<Option<QueryResult>>,
    multi_statements: Vec<String>,
    executed_statements: Vec<String>,
    selected_result_index: usize,
    editor_focus_requested: bool,
    editor_height: Option<f32>,
    bottom_panel_collapsed: bool,
    /// 结果面板已关闭：不渲染底部面板与折叠条，重新执行或手动打开时恢复
    bottom_panel_closed: bool,
    /// 本次执行新增的结果页数量（用于判断是否切到结果页 / 触发编辑上下文分析）
    run_result_count: usize,
    /// 每个结果页的稳定编号（关闭中间结果页后不重新编号）
    result_serials: Vec<u64>,
    /// 下一个结果页编号
    next_result_serial: u64,
    saved_queries_panel_visible: bool,
    saved_queries_panel_width: Option<f32>,
    /// 已保存查询树展开状态（节点 key 集合，空 = 全展开）
    saved_query_tree_collapsed: HashSet<String>,
    /// 已保存查询树自定义排序（node_key → order），与 saved_query_tree_order 表对应
    saved_query_tree_order: HashMap<String, i32>,
    /// 已保存查询拖拽状态：正在被拖拽的节点
    saved_query_drag_source: Option<SavedQueryDragSource>,
    /// 已保存查询拖拽目标位置（用于指示线显示）
    saved_query_drag_target: Option<DropTarget>,
    /// 括号折叠状态（只增删此列表，不改 sql）
    folded: Vec<crate::fold::FoldRegion>,
    /// 当前可折叠候选（每帧/sql 变化时刷新）
    fold_candidates: Vec<crate::fold::FoldCandidate>,
    /// 生成 fold_candidates 时的 sql 快照，避免每帧重扫大 SQL
    fold_candidates_sql_snapshot: String,
    /// 折叠后的显示文本与偏移映射（None = 无折叠，display == sql）
    fold_display: Option<crate::fold::FoldDisplay>,
    /// 生成 fold_display 时的 sql 快照，用于检测是否需要重建
    fold_display_sql_snapshot: String,
    selected_saved_query_id: Option<String>,
    /// 底部面板布局快照（是否展开/折叠/关闭 + 编辑器高度），布局变化后重新定位已保存查询
    saved_query_layout_snapshot: Option<(bool, bool, bool, u32)>,
    /// 定位按钮触发的待定位节点 key（树渲染到该行时滚动到可见并清空）
    saved_query_locate_target: Option<String>,
    /// Original SQL text when a saved query was loaded; used to detect modifications.
    selected_saved_query_sql: Option<String>,
    /// Original connection_id when a saved query was loaded; used to detect modifications.
    selected_saved_query_connection_id: Option<String>,
    /// Original database when a saved query was loaded; used to detect modifications.
    selected_saved_query_database: Option<String>,
    autocomplete: AutocompleteState,
    /// Pending cursor position after autocomplete commit (char index).
    autocomplete_cursor_target: Option<usize>,
    /// 是否为没有 LIMIT 的 SELECT 自动追加 LIMIT 1000（工具栏可切换）
    limit_result_rows: bool,
    /// 「仅查询」：勾选后只允许执行查询语句（工具栏可切换，默认勾选）
    query_only: bool,
    /// 本次执行是否真的追加了默认行数限制
    row_limit_applied: bool,
    /// 上一次执行模式，供结果区「显示全部」原样重跑
    last_execute_mode: Option<ExecuteMode>,
    /// 下一次执行跳过默认行数限制（一次性）
    force_unlimited_once: bool,
    /// 执行中为 Some；置位即中断当前在途语句
    cancel_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    explain_tree: Option<Vec<ExplainNode>>,
    is_explain: bool,
    explain_view_mode: ExplainViewMode,
    query_explain_json: Option<String>,
    search: TableSearchState,
    find: EditorFindState,
    /// 可编辑查询上下文（简单单表 SELECT 时自动创建）
    edit_context: Option<QueryEditContext>,
    /// 结果切换后标记需要重新分析编辑上下文
    pending_edit_context_analysis: bool,
    /// 编辑上下文分析进行中（用于避免「只读」标记在加载期间闪烁）
    edit_context_pending: bool,
    /// 手动编辑模式：等待用户输入表名
    manual_edit_prompt: bool,
    /// 流式模式的 AI 响应接收器
    ai_stream_rx: Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
    /// AI 后台任务句柄：停止生成 / 关闭标签时 abort，避免任务继续跑
    ai_task: Option<tokio::task::JoinHandle<()>>,
    /// AI 对话历史
    ai_conversation: Vec<AiMessage>,
    /// 流式模式下当前正在接收的文本片段
    ai_streaming_text: String,
    /// AI 是否正在流式输出
    ai_is_streaming: bool,
    /// 历史列表是否正在异步加载
    history_loading: bool,
    /// 流式完成通知接收器
    ai_done_rx: Option<
        tokio::sync::oneshot::Receiver<Result<ai_service::ChatResponse, ai_service::AiError>>,
    >,
    /// AI 对话输入框内容
    ai_input: String,
    /// 处于“文本选择”模式的 AI 消息行号（该条正文改为可框选/⌘A 的纯文本视图）
    ai_text_select_rows: BTreeSet<usize>,
    /// Markdown 渲染缓存
    md_cache: CommonMarkCache,
}

impl Drop for QueryTabState {
    fn drop(&mut self) {
        // 关闭标签/退出时中断 AI 任务，避免后台继续跑网络请求与工具循环
        if let Some(task) = self.ai_task.take() {
            task.abort();
        }
    }
}

impl Clone for QueryTabState {
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            title: self.title.clone(),
            connection_id: self.connection_id.clone(),
            database: self.database.clone(),
            database_kind: self.database_kind,
            fold_candidates_kind: self.fold_candidates_kind,
            sql: self.sql.clone(),
            file_path: self.file_path.clone(),
            file_saved_text: self.file_saved_text.clone(),
            file_disk_mtime: self.file_disk_mtime,
            file_dirty_since: self.file_dirty_since,
            cursor_range: self.cursor_range,
            column_block: self.column_block.clone(),
            extra_cursors: self.extra_cursors.clone(),
            option_drag_start: self.option_drag_start.clone(),
            result: self.result.clone(),
            history: self.history.clone(),
            saved_queries: self.saved_queries.clone(),
            all_saved_queries: self.all_saved_queries.clone(),
            messages: self.messages.clone(),
            error: self.error.clone(),
            active_bottom_tab: self.active_bottom_tab,
            last_executed_sql: self.last_executed_sql.clone(),
            last_execute_batch: self.last_execute_batch.clone(),
            result_sort: self.result_sort.clone(),
            result_selections: self.result_selections.clone(),
            column_order: self.column_order.clone(),
            column_drag: self.column_drag.clone(),
            result_column_widths: self.result_column_widths.clone(),
            result_column_resize_drag: self.result_column_resize_drag,
            result_row_number_width: self.result_row_number_width,
            result_row_num_resize_drag: self.result_row_num_resize_drag,
            multi_results: self.multi_results.clone(),
            multi_statements: self.multi_statements.clone(),
            executed_statements: self.executed_statements.clone(),
            selected_result_index: self.selected_result_index,
            editor_focus_requested: self.editor_focus_requested,
            editor_height: self.editor_height,
            bottom_panel_collapsed: self.bottom_panel_collapsed,
            bottom_panel_closed: self.bottom_panel_closed,
            run_result_count: self.run_result_count,
            result_serials: self.result_serials.clone(),
            next_result_serial: self.next_result_serial,
            saved_queries_panel_visible: self.saved_queries_panel_visible,
            saved_queries_panel_width: self.saved_queries_panel_width,
            saved_query_tree_collapsed: self.saved_query_tree_collapsed.clone(),
            saved_query_tree_order: self.saved_query_tree_order.clone(),
            saved_query_drag_source: self.saved_query_drag_source.clone(),
            saved_query_drag_target: self.saved_query_drag_target.clone(),
            folded: self.folded.clone(),
            fold_candidates: self.fold_candidates.clone(),
            fold_candidates_sql_snapshot: self.fold_candidates_sql_snapshot.clone(),
            fold_display: self.fold_display.clone(),
            fold_display_sql_snapshot: self.fold_display_sql_snapshot.clone(),
            selected_saved_query_id: self.selected_saved_query_id.clone(),
            saved_query_layout_snapshot: self.saved_query_layout_snapshot,
            saved_query_locate_target: self.saved_query_locate_target.clone(),
            selected_saved_query_sql: self.selected_saved_query_sql.clone(),
            selected_saved_query_connection_id: self.selected_saved_query_connection_id.clone(),
            selected_saved_query_database: self.selected_saved_query_database.clone(),
            autocomplete: self.autocomplete.clone(),
            autocomplete_cursor_target: self.autocomplete_cursor_target,
            limit_result_rows: self.limit_result_rows,
            query_only: self.query_only,
            row_limit_applied: self.row_limit_applied,
            last_execute_mode: self.last_execute_mode.clone(),
            force_unlimited_once: self.force_unlimited_once,
            cancel_flag: self.cancel_flag.clone(),
            explain_tree: self.explain_tree.clone(),
            is_explain: self.is_explain,
            explain_view_mode: self.explain_view_mode.clone(),
            query_explain_json: self.query_explain_json.clone(),
            search: self.search.clone(),
            find: self.find.clone(),
            edit_context: self.edit_context.clone(),
            pending_edit_context_analysis: self.pending_edit_context_analysis,
            edit_context_pending: self.edit_context_pending,
            manual_edit_prompt: self.manual_edit_prompt,
            ai_stream_rx: None,
            ai_task: None,
            ai_conversation: self.ai_conversation.clone(),
            ai_streaming_text: self.ai_streaming_text.clone(),
            ai_is_streaming: self.ai_is_streaming,
            history_loading: self.history_loading,
            ai_done_rx: None,
            ai_input: self.ai_input.clone(),
            ai_text_select_rows: self.ai_text_select_rows.clone(),
            md_cache: CommonMarkCache::default(),
        }
    }
}

/// SQL 查询页的内联编辑上下文。当检测到简单单表 SELECT 时创建。
#[derive(Clone)]
struct QueryEditContext {
    /// 查询所针对的表
    table_ref: TableRef,
    /// 数据库类型（MySQL / Postgres）
    database_kind: DatabaseKind,
    /// 表定义（异步加载中时为 None）
    definition: Option<TableDefinition>,
    /// 原始 SQL（用于保存后重新执行刷新）
    source_sql: String,
    /// 当前正在编辑的单元格
    editing_cell: Option<TableCellEditState>,
    /// 待保存的变更
    pending_cell_changes: BTreeMap<(usize, String), PendingCellChange>,
    /// 本帧是否刚提交了编辑
    committed_edit_this_frame: bool,
    /// 延迟保存动作（Enter 提交编辑后下一帧触发保存）
    deferred_save_action: bool,
}

impl QueryEditContext {
    /// 是否有尚未保存的单元格修改（含正在编辑但未提交的输入）。
    ///
    /// 待保存修改以 `(行号, 列名)` 为键，而行号是"当前显示顺序的下标"。
    /// 任何会改变行顺序或行来源的操作（本地排序、切换结果页）都必须先用本方法拦截，
    /// 否则保存时会把修改写到另一条记录上。
    pub(super) fn has_unsaved_changes(&self) -> bool {
        !self.pending_cell_changes.is_empty()
            || self.editing_cell.as_ref().is_some_and(|edit| {
                edit.value != edit.original_value || edit.is_null != edit.original_is_null
            })
    }
}

/// 查询历史/收藏的快照（后台线程读取，UI 线程只负责回填）
struct QueryLibrarySnapshot {
    history: Vec<(String, String, chrono::DateTime<chrono::Utc>, u128, bool)>,
    saved_queries: Vec<SavedQueryEntry>,
    all_saved_queries: Vec<SavedQueryEntry>,
}

/// 编辑上下文的后台解析结果
struct EditContextResolution {
    trigger: QueryEditContextTrigger,
    /// EXECUTE → SELECT @var 拿到的完整 SQL
    resolved_sql: Option<String>,
    /// information_schema 前缀匹配到的表
    partial_table: Option<TableRef>,
}

struct QueryDefinitionLoadResult {
    tab_id: String,
    result_index: usize,
    definition: Result<TableDefinition, String>,
    table_ref: TableRef,
    db_kind: DatabaseKind,
    source_sql: String,
}

/// 延迟触发查询编辑上下文初始化的参数
#[derive(Clone)]
struct QueryEditContextTrigger {
    tab_id: String,
    sql: String,
    connection_id: String,
    database: Option<String>,
    result_index: usize,
    /// 所有语句（用于 EXECUTE → PREPARE → SET 回溯）
    all_statements: Vec<String>,
}

#[derive(Clone)]
struct GenerateDataProgress {
    completed: usize,
    total: usize,
}

enum GenerateDataEvent {
    Progress { completed: usize, total: usize },
    Done(Result<usize, String>),
}

#[derive(Clone, Debug)]
enum ColumnConstraint {
    Range { min: String, max: String },
    Enum(Vec<String>),
    Regex(String),
}

/// 列约束的临时编辑状态（未应用前不修改实际约束）
#[derive(Clone, Debug)]
struct ConstraintEditState {
    kind: u8, // 0=Range, 1=Enum, 2=Regex
    range_min: String,
    range_max: String,
    enum_text: String,
    regex_pattern: String,
}

impl Default for ConstraintEditState {
    fn default() -> Self {
        Self {
            kind: 1,
            range_min: "0".into(),
            range_max: "100".into(),
            enum_text: String::new(),
            regex_pattern: String::new(),
        }
    }
}

#[derive(Clone)]
struct TableTabState {
    id: String,
    table: TableRef,
    title: String,
    database_kind: DatabaseKind,
    definition: Option<TableDefinition>,
    preview: Option<QueryResult>,
    preview_column_widths: Vec<f32>,
    error: Option<String>,
    active_view: TableViewMode,
    preview_sort: TableSortState,
    preview_filter: TableFilterState,
    show_preview_filter: bool,
    show_preview_sort: bool,
    preview_limit_enabled: bool,
    preview_page_size: u32,
    current_page: usize,
    last_preview_sql: Option<String>,
    selected_preview_row: Option<usize>,
    selected_preview_rows: BTreeSet<usize>,
    selection_anchor_row: Option<usize>,
    editing_cell: Option<TableCellEditState>,
    pending_cell_changes: BTreeMap<(usize, String), PendingCellChange>,
    committed_edit_this_frame: bool,
    deferred_save_action: bool,
    pending_insert_row: Option<BTreeMap<String, QueryCellValue>>,
    scroll_to_insert_row: bool,
    selected_columns: BTreeSet<usize>,
    /// Shift 连选列的锚点列索引
    column_selection_anchor: Option<usize>,
    // 矩形选区
    cell_selection_anchor: Option<(usize, usize)>,
    cell_selection_current: Option<(usize, usize)>,
    cell_selection_typing: bool,
    cell_selection_input: String,
    cell_selection_focus_requested: bool,
    cell_selection_is_null: bool,
    cell_selection_auto_scroll_y: f32,
    cell_selection_drag_started: bool,
    // 结构编辑状态
    editing_structure: bool,
    show_structure_sql_preview: bool,
    show_index_sql_preview: bool,
    edited_columns: Vec<EditableColumn>,
    edited_table_comment: String,
    edited_engine: String,
    edited_charset: String,
    selected_structure_row: Option<usize>,
    pending_indexes: Vec<PendingIndex>,
    deleted_indexes: BTreeSet<usize>,
    add_index_dialog_open: bool,
    add_index_needs_focus: bool,
    new_index_name: String,
    new_index_columns: Vec<usize>,
    new_index_unique: bool,
    new_index_kind: String,
    new_index_method: String,
    // 列筛选/排序状态
    hidden_columns: BTreeSet<String>,
    column_order: Vec<String>,
    column_drag: Option<TableColumnDragState>,
    column_resize_drag: Option<(usize, f32)>,
    preview_row_number_width: f32,
    row_num_resize_drag: Option<f32>,
    structure_col_widths: Vec<f32>,
    structure_resize_drag: Option<(usize, f32)>,
    index_col_widths: Vec<f32>,
    index_resize_drag: Option<(usize, f32)>,
    show_column_filter: bool,
    search: TableSearchState,
    // 筛选值智能提示稳定缓存：列名 → [(值, 出现次数)]。
    // 同一表页签内持续累积，不随当前筛选结果缩小；出现次数仅用于排序，不对外显示。
    filter_value_suggestions: HashMap<String, Vec<(String, usize)>>,
    // MongoDB 游标分页：每页最后一条的 _id
    mongo_page_cursors: Vec<String>,
    // 生成测试数据
    show_generate_data_popup: bool,
    generate_data_needs_focus: bool,
    generate_data_count: String,
    generate_data_running: bool,
    generate_data_progress: Option<GenerateDataProgress>,
    generate_data_null_columns: std::collections::HashSet<String>,
    generate_data_default_columns: std::collections::HashSet<String>,
    generate_data_constraints: std::collections::HashMap<String, ColumnConstraint>,
    generate_data_expanded_col: Option<String>,
    generate_data_regex_tests: std::collections::HashMap<String, Vec<String>>,
    generate_data_edit_state: Option<(String, ConstraintEditState)>,
}

#[derive(Clone)]
struct RoutineTabState {
    id: String,
    title: String,
    connection_id: String,
    database_kind: DatabaseKind,
    routine: core_domain::RoutineRef,
    definition: Option<core_domain::RoutineDefinition>,
    error: Option<String>,
    loading: bool,
}

impl Default for TableSortState {
    fn default() -> Self {
        Self {
            clauses: vec![TableSortClause::default()],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TableSortClause {
    column: Option<String>,
    descending: bool,
    enabled: bool,
}

impl Default for TableSortClause {
    fn default() -> Self {
        Self {
            column: None,
            descending: false,
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TableSortState {
    clauses: Vec<TableSortClause>,
}

/// 表头列拖拽排序状态
#[derive(Clone)]
struct TableColumnDragState {
    source_index: usize,
    target_index: usize,
    /// 插入线当前 X（lerp 平滑）
    line_x: f32,
    line_x_target: f32,
    /// 幽灵列 offset_x（lerp 平滑）
    ghost_x: f32,
    ghost_x_target: f32,
    just_started: bool,
    /// 边缘自动滚动速度（正=右，负=左），用于 lerp 平滑
    scroll_speed_x: f32,
}

impl TableColumnDragState {
    fn new(source_index: usize, target_index: usize, initial_x: f32) -> Self {
        Self {
            source_index,
            target_index,
            line_x: initial_x,
            line_x_target: initial_x,
            ghost_x: 0.0,
            ghost_x_target: 0.0,
            just_started: true,
            scroll_speed_x: 0.0,
        }
    }
}

#[derive(Clone, Default)]
struct TableSearchState {
    open: bool,
    keyword: String,
    committed_keyword: String,
    matches: Vec<(usize, usize)>,
    match_set: HashSet<(usize, usize)>,  // 用于 O(1) 查找
    current_index: usize,
    scroll_to_row: Option<usize>,
    request_focus: bool,
    needs_recompute: bool,
    use_regex: bool,
}

#[derive(Clone, Default)]
struct EditorFindState {
    open: bool,
    find_text: String,
    replace_text: String,
    show_replace: bool,
    case_sensitive: bool,
    use_regex: bool,
    matches: Vec<(usize, usize)>,    // (byte_start, byte_end)
    current_index: usize,
    error_message: String,
    request_focus: bool,
    request_scroll_to_current: bool,
    last_sql: String,                 // 用于检测 SQL 变化，避免匹配偏移过期
    regex_pending: bool,
    regex_debounce_frame: u32,
}

impl EditorFindState {
    /// 计算搜索匹配，返回匹配总数
    fn recompute(&mut self, sql: &str) -> usize {
        self.error_message.clear();
        self.matches.clear();
        self.current_index = 0;
        self.last_sql = sql.to_string();

        if self.find_text.is_empty() {
            return 0;
        }

        if self.use_regex {
            match regex::RegexBuilder::new(&self.find_text).multi_line(true).build() {
                Ok(re) => {
                    for m in re.find_iter(sql) {
                        self.matches.push((m.start(), m.end()));
                    }
                }
                Err(_) => {}
            }
        } else {
            let haystack = if self.case_sensitive {
                sql.to_string()
            } else {
                sql.to_lowercase()
            };
            let needle = if self.case_sensitive {
                self.find_text.clone()
            } else {
                self.find_text.to_lowercase()
            };
            let mut start = 0usize;
            while let Some(pos) = haystack[start..].find(&needle) {
                let abs_start = start + pos;
                let abs_end = abs_start + needle.len();
                self.matches.push((abs_start, abs_end));
                start = abs_end;
            }
        }
        self.request_scroll_to_current = !self.matches.is_empty();
        self.matches.len()
    }

    /// 移动到下一个匹配（向前），返回是否成功移动
    fn next(&mut self) -> bool {
        if self.matches.is_empty() {
            return false;
        }
        if self.current_index + 1 < self.matches.len() {
            self.current_index += 1;
        } else {
            self.current_index = 0;
        }
        self.request_scroll_to_current = true;
        true
    }

    /// 移动到上一个匹配（向后），返回是否成功移动
    fn prev(&mut self) -> bool {
        if self.matches.is_empty() {
            return false;
        }
        if self.current_index > 0 {
            self.current_index -= 1;
        } else {
            self.current_index = self.matches.len().saturating_sub(1);
        }
        self.request_scroll_to_current = true;
        true
    }

    /// 替换当前匹配位置的文本，返回新的 sql。
    ///
    /// 匹配区间可能已过期（正则模式下编辑 SQL 不会重算 matches），
    /// 越界或落在非字符边界时返回 `None`，不能直接切片。
    fn replace(&self, sql: &str) -> Option<String> {
        if self.matches.is_empty() || self.last_sql != sql {
            return None;
        }
        let &(start, end) = self.matches.get(self.current_index)?;
        if end < start || end > sql.len() {
            return None;
        }
        if !sql.is_char_boundary(start) || !sql.is_char_boundary(end) {
            return None;
        }
        let removed = end - start;
        let mut result = String::with_capacity(sql.len() - removed + self.replace_text.len());
        result.push_str(&sql[..start]);
        result.push_str(&self.replace_text);
        result.push_str(&sql[end..]);
        Some(result)
    }

    /// 替换全部匹配，返回新的 sql
    fn replace_all(&self, sql: &str) -> Option<String> {
        if self.matches.is_empty() || self.last_sql != sql {
            return None;
        }
        let mut result = String::with_capacity(sql.len());
        let mut last = 0usize;
        for &(start, end) in &self.matches {
            if end < start || end > sql.len() || start < last {
                return None;
            }
            if !sql.is_char_boundary(start) || !sql.is_char_boundary(end) {
                return None;
            }
            result.push_str(&sql[last..start]);
            result.push_str(&self.replace_text);
            last = end;
        }
        result.push_str(&sql[last..]);
        Some(result)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TableFilterState {
    clauses: Vec<TableFilterClause>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TableFilterClause {
    joiner: TableFilterJoiner,
    column: Option<String>,
    column_type: Option<String>,
    operator: TableFilterOperator,
    value: String,
    second_value: String,
    enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TableFilterJoiner {
    And,
    Or,
}

#[derive(Clone, Copy)]
enum TableHeaderSortChoice {
    Ascending,
    Descending,
    Clear,
}

enum TableHeaderCopyAction {
    CopyData,
    CopyAsInCondition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TableFilterOperator {
    #[default]
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Contains,
    NotContains,
    BeginsWith,
    NotBeginsWith,
    EndsWith,
    NotEndsWith,
    IsNull,
    IsNotNull,
    IsEmpty,
    IsNotEmpty,
    Between,
    NotBetween,
    InList,
    NotInList,
    Custom,
}

#[derive(Clone, PartialEq, Eq)]
struct TableCellEditState {
    target: TableEditTarget,
    column: String,
    value: String,
    is_null: bool,
    original_value: String,
    original_is_null: bool,
    focus_requested: bool,
}

#[derive(Clone)]
struct PendingCellChange {
    column: String,
    old_value: String,
    old_is_null: bool,
    new_value: String,
    new_is_null: bool,
}

#[derive(Clone)]
struct EditableColumn {
    name: String,
    original_name: String,
    data_type: String,
    nullable: bool,
    primary_key: bool,
    auto_increment: bool,
    on_update_current_timestamp: bool,
    default_value: String,
    comment: String,
    is_new: bool,
    is_dropped: bool,
    needs_focus: bool,
}

#[derive(Clone)]
struct PendingIndex {
    name: String,
    columns: Vec<String>,
    unique: bool,
    kind: String,
    method: String,
}

#[derive(Clone)]
struct ExistingIndex {
    name: String,
    columns: Vec<String>,
    unique: bool,
    kind: String,
    method: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TableEditTarget {
    ExistingRow(usize),
    PendingInsert,
}

#[derive(Clone)]
struct PendingDeleteConfirmation {
    active_tab: usize,
    table_name: String,
    row_indices: Vec<usize>,
    confirm_on_enter: bool,
}


#[derive(Clone)]
enum DdlAction {
    CreateDatabase { connection_id: String },
    RenameDatabase { connection_id: String, old_name: String },
    DropDatabase { connection_id: String, name: String },
    CreateSchema { connection_id: String, database: String },
    RenameSchema { connection_id: String, database: String, old_name: String },
    DropSchema { connection_id: String, database: String, name: String },
    DropTable { connection_id: String, database: String, schema: Option<String>, name: String, is_view: bool, kind: DatabaseKind },
    TruncateTable { connection_id: String, database: String, schema: Option<String>, name: String, kind: DatabaseKind },
    RenameTable { connection_id: String, database: String, schema: Option<String>, old_name: String, is_view: bool, kind: DatabaseKind },
    CopyTable { connection_id: String, database: String, schema: Option<String>, name: String, new_name: String, include_data: bool, is_view: bool, kind: DatabaseKind },
    DropRoutine { connection_id: String, database: String, schema: Option<String>, name: String, is_procedure: bool, kind: DatabaseKind },
}

#[derive(Clone)]
struct DdlInputDialog {
    title: String,
    placeholder: String,
    value: String,
    action: DdlAction,
    confirm_on_enter: bool,
    /// 创建数据库时的字符集
    charset: String,
    /// 创建数据库时的排序规则
    collation: String,
    /// 第二个输入框（MongoDB 创建数据库时填写集合名）
    second_placeholder: String,
    second_value: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfigPassphraseMode {
    Export,
    Import,
}

#[derive(Clone)]
struct ConfigPassphraseDialog {
    mode: ConfigPassphraseMode,
    path: std::path::PathBuf,
    passphrase: String,
}

#[derive(Clone)]
struct DdlPendingDelete {
    title: String,
    name: String,
    action: DdlAction,
    confirm_on_enter: bool,
    is_truncate: bool,
    batch_count: usize,
    names: Vec<String>,
}

struct TreeRenameState {
    node_id: String,
    connection_id: String,
    database: String,
    schema: Option<String>,
    old_name: String,
    edit_value: String,
    is_view: bool,
    kind: DatabaseKind,
    pending: Option<(String, DdlAction, Receiver<Result<(), String>>)>,
}

#[derive(Clone)]
struct SavedQueryDialogState {
    mode: SavedQueryDialogMode,
    connection_id: String,
    connection_name: String,
    database: Option<String>,
    title_input: String,
}

#[derive(Clone)]
enum SavedQueryDialogMode {
    Save,
    Update { entry_id: String },
    Rename {
        entry_id: String,
    },
}

#[derive(Clone)]
struct PendingSavedQueryDelete {
    active_tab: usize,
    entry_id: String,
    connection_id: String,
    title: String,
    confirm_on_enter: bool,
}

#[derive(Clone)]
struct ConnectionFormState {
    name: String,
    kind: DatabaseKind,
    group_name: String,
    host: String,
    port: String,
    username: String,
    password: String,
    default_database: String,
    save_password: bool,
    ssl_mode: SslMode,
    direct_connection: bool,
    replica_set: String,
    connection_uri: String,
    file_path: String,
    ssl_ca_cert: String,
    ssl_client_cert: String,
    ssl_client_key: String,
    ssl_client_key_password: String,
    mongo_auth_source: String,
    mongo_read_preference: String,
    ssh_tunnel_enabled: bool,
    ssh_host: String,
    ssh_port: String,
    ssh_username: String,
    ssh_auth_method: SshAuthMethod,
    ssh_password: String,
    ssh_private_key_path: String,
    ssh_passphrase: String,
    proxy_enabled: bool,
    proxy_type: ProxyType,
    proxy_host: String,
    proxy_port: String,
    proxy_username: String,
    proxy_password: String,
    advanced_tab: bool,
    advanced_section: u8,
}

impl Default for ConnectionFormState {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: DatabaseKind::MySql,
            group_name: String::new(),
            host: "127.0.0.1".into(),
            port: "3306".into(),
            username: String::new(),
            password: String::new(),
            default_database: String::new(),
            save_password: true,
            ssl_mode: SslMode::Prefer,
            direct_connection: false,
            replica_set: String::new(),
            connection_uri: String::new(),
            file_path: String::new(),
            ssl_ca_cert: String::new(),
            ssl_client_cert: String::new(),
            ssl_client_key: String::new(),
            ssl_client_key_password: String::new(),
            mongo_auth_source: String::new(),
            mongo_read_preference: String::new(),
            ssh_tunnel_enabled: false,
            ssh_host: "127.0.0.1".into(),
            ssh_port: "22".into(),
            ssh_username: String::new(),
            ssh_auth_method: SshAuthMethod::Password,
            ssh_password: String::new(),
            ssh_private_key_path: String::new(),
            ssh_passphrase: String::new(),
            proxy_enabled: false,
            proxy_type: ProxyType::Socks5,
            proxy_host: "127.0.0.1".into(),
            proxy_port: "1080".into(),
            proxy_username: String::new(),
            proxy_password: String::new(),
            advanced_tab: false,
            advanced_section: 0,
        }
    }
}

struct RegexGenCtx {
    seed: u64,
    pos: usize,
}

impl RegexGenCtx {
    fn next_seed(&mut self) -> u64 {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        self.seed
    }
}

fn collect_unicode_class_chars(class: &regex_syntax::hir::ClassUnicode) -> Vec<char> {
    let mut chars = Vec::new();
    // 优先取 ASCII 范围（\d \w \s 等会包含 ASCII 子范围）
    for r in class.ranges() {
        let start = r.start() as u32;
        let end = r.end() as u32;
        if start < 128 {
            for c in start..=end.min(127) {
                if let Some(ch) = char::from_u32(c) {
                    chars.push(ch);
                }
            }
        }
    }
    // 没有 ASCII 范围（如 [一-龥]），取前 100 个 Unicode 字符
    if chars.is_empty() {
        for r in class.ranges() {
            let start = r.start() as u32;
            let end = r.end() as u32;
            for c in start..=end.min(start + 100) {
                if let Some(ch) = char::from_u32(c) {
                    chars.push(ch);
                }
            }
        }
    }
    if chars.is_empty() { vec!['x'] } else { chars }
}

fn gen_from_hir(hir: &regex_syntax::hir::Hir, ctx: &mut RegexGenCtx) -> Option<String> {
    use regex_syntax::hir::HirKind;
    match hir.kind() {
        HirKind::Empty => Some(String::new()),
        HirKind::Literal(lit) => {
            let s = String::from_utf8_lossy(&lit.0);
            Some(s.to_string())
        }
        HirKind::Class(class) => {
            let chars = match class {
                regex_syntax::hir::Class::Unicode(u) => collect_unicode_class_chars(u),
                regex_syntax::hir::Class::Bytes(b) => {
                    b.ranges().iter().flat_map(|r| {
                        (r.start()..=r.end()).map(|b| b as char)
                    }).collect()
                }
            };
            if chars.is_empty() { return Some("x".to_string()); }
            let idx = ctx.next_seed() as usize % chars.len();
            Some(chars[idx].to_string())
        }
        HirKind::Look(_) => Some(String::new()),
        HirKind::Repetition(rep) => {
            let min = rep.min as usize;
            let max = rep.max.map(|m| m as usize).unwrap_or(min + 5).min(20);
            let count = if max > min {
                min + ctx.next_seed() as usize % (max - min + 1)
            } else {
                min
            };
            let mut result = String::new();
            for _ in 0..count {
                result.push_str(&gen_from_hir(&rep.sub, ctx)?);
            }
            Some(result)
        }
        HirKind::Capture(cap) => gen_from_hir(&cap.sub, ctx),
        HirKind::Concat(exprs) => {
            let mut result = String::new();
            for expr in exprs {
                result.push_str(&gen_from_hir(expr, ctx)?);
            }
            Some(result)
        }
        HirKind::Alternation(alts) => {
            if alts.is_empty() { return Some(String::new()); }
            let idx = ctx.next_seed() as usize % alts.len();
            gen_from_hir(&alts[idx], ctx)
        }
    }
}

impl DesktopApp {
    pub fn new(
        runtime: Runtime,
        services: AppServices,
        log_buffer: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        menu_event_rx: Option<Receiver<muda::MenuEvent>>,
        native_menu: Option<muda::Menu>,
        menu_file: Option<muda::Submenu>,
        menu_view: Option<muda::Submenu>,
        menu_settings: Option<muda::Submenu>,
        menu_tools: Option<muda::Submenu>,
        menu_slow_query: Option<muda::MenuItem>,
        menu_shortcuts: Option<muda::MenuItem>,
        menu_log: Option<muda::MenuItem>,
        menu_lang: Option<muda::MenuItem>,
        menu_scroll_speed: Option<muda::MenuItem>,
        menu_theme: Option<muda::Submenu>,
        menu_tab_back: Option<muda::MenuItem>,
        menu_tab_forward: Option<muda::MenuItem>,
        menu_recent_tabs: Option<muda::MenuItem>,
        menu_ai: Option<muda::Submenu>,
        menu_ai_settings: Option<muda::MenuItem>,
        menu_new_connection: Option<muda::MenuItem>,
        menu_new_query: Option<muda::MenuItem>,
        menu_import: Option<muda::MenuItem>,
        menu_export: Option<muda::MenuItem>,
        menu_about: Option<muda::PredefinedMenuItem>,
        menu_quit: Option<muda::PredefinedMenuItem>,
        locale: Locale,
    ) -> Self {
        // 加载已保存的语言，优先于系统检测
        let locale = if let Ok(Some(saved)) = services.load_ui_state("locale") {
            Locale::from_code(&saved).unwrap_or(locale)
        } else {
            locale
        };
        set_locale(locale);

        // 启动连接池的 keepalive（此时 tokio runtime 已存在）
        services.start_keepalive();

        let connections = services.list_connections().unwrap_or_default();
        let selected_connection = None;
        let sidebar_width = services
            .load_ui_state("sidebar_width")
            .ok()
            .flatten()
            .and_then(|value| value.parse::<f32>().ok())
            .map(|value| value.clamp(180.0, 300.0))
            .unwrap_or(200.0);
        let sidebar_collapsed = services
            .load_ui_state("sidebar_collapsed")
            .ok()
            .flatten()
            .map(|value| value == "1")
            .unwrap_or(false);
        let ddl_panel_default_expanded = services
            .load_ui_state("ddl_panel_expanded")
            .ok()
            .flatten()
            .map(|value| value == "1")
            .unwrap_or(true);
        let theme_str = services
            .load_ui_state("theme_v2")
            .ok()
            .flatten()
            .unwrap_or_else(|| "dark_cool".into());
        let use_dark_theme = !theme_str.starts_with("light");
        let dark_variant = ui_theme::DarkVariant::from_str(&theme_str);
        let light_variant = ui_theme::LightVariant::from_str(&theme_str);
        let zoom_factor = services
            .load_ui_state("zoom_factor")
            .ok()
            .flatten()
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(1.0)
            .clamp(0.5, 3.0);
        let default_scroll_speed = if cfg!(target_os = "macos") { 5.0 } else { 7.0 };
        let scroll_speed = services
            .load_ui_state("scroll_speed")
            .ok()
            .flatten()
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(default_scroll_speed)
            .clamp(0.1, 100.0);
        // 加载多模型配置（兼容旧单配置格式）
        let ai_model_store = {
            let store_json = services.load_ui_state("ai_model_store").ok().flatten().unwrap_or_default();
            let mut migrated_from_legacy = false;
            let mut store = if store_json.is_empty() {
                // 尝试从旧格式迁移
                if let Some(old_config) = AiConfig::from_json(
                    &services.load_ui_state("ai_config").ok().flatten().unwrap_or_default(),
                ) {
                    let mut s = AiModelStore::default();
                    s.add(tr!("默认模型").to_string(), old_config);
                    migrated_from_legacy = true;
                    s
                } else {
                    AiModelStore::default()
                }
            } else {
                AiModelStore::from_json(&store_json)
            };
            // API Key 只从加密库读取；旧版本曾把 Key 明文写在 ui_state 里，
            // 这里顺带迁移到加密库，并回写不含 Key 的配置覆盖历史明文。
            let mut can_scrub = true;
            for (index, entry) in store.models.iter_mut().enumerate() {
                let key_id = ai_api_key_id(&entry.id);
                // 旧版本用数组下标做 key，首次启动时迁移到这个模型的稳定 id
                let legacy_key_id = format!("freedb_ai_api_key_{index}");
                let secured_key = services
                    .load_password(&key_id)
                    .ok()
                    .flatten()
                    .filter(|key| !key.is_empty());
                let legacy_key = services
                    .load_password(&legacy_key_id)
                    .ok()
                    .flatten()
                    .filter(|key| !key.is_empty());
                let api_key = match &mut entry.config.provider {
                    ai_service::AiProviderKind::OpenAI { api_key, .. }
                    | ai_service::AiProviderKind::Claude { api_key, .. } => api_key,
                };
                match secured_key {
                    Some(key) => *api_key = key,
                    None if legacy_key.is_some() => {
                        let key = legacy_key.unwrap_or_default();
                        *api_key = key.clone();
                        if services.save_password(&key_id, &key).is_err() {
                            can_scrub = false;
                        }
                    }
                    None if api_key.is_empty() => {}
                    None => {
                        // 旧版本把明文 Key 写在 ui_state 里，搬到加密库
                        if services.save_password(&key_id, api_key).is_err() {
                            can_scrub = false;
                        }
                    }
                }
                // 迁移完成后删除旧下标键，避免删除模型后遗留、错配给新模型
                let _ = services.delete_password(&legacy_key_id);
            }
            if can_scrub && (!store.models.is_empty() || !store_json.is_empty()) {
                let _ = services.save_ui_state("ai_model_store", &store.to_json());
                if migrated_from_legacy {
                    if let Some(entry) = store.models.first() {
                        let legacy = AiConfig { provider: entry.config.provider.clone() };
                        let _ = services.save_ui_state("ai_config", &legacy.to_json());
                    }
                }
            }
            store
        };
        let ai_settings_form = {
            let mut form = AiSettingsForm::default();
            if let Some(config) = ai_model_store.active() {
                form.name = ai_model_store.models.get(ai_model_store.active_index)
                    .map(|e| e.name.clone()).unwrap_or_default();
                match &config.provider {
                    ai_service::AiProviderKind::OpenAI { api_key, base_url, model } => {
                        form.provider_type = AiSettingsProviderType::OpenAI;
                        form.api_key = api_key.clone();
                        form.base_url = base_url.clone();
                        form.model = model.clone();
                    }
                    ai_service::AiProviderKind::Claude { api_key, base_url, model } => {
                        form.provider_type = AiSettingsProviderType::Claude;
                        form.api_key = api_key.clone();
                        form.base_url = base_url.clone();
                        form.model = model.clone();
                    }
                }
            }
            form
        };
        // 已保存查询树展开状态：启动时从 ui_state 加载，供新建 tab 使用（空 = 默认全展开）
        let saved_query_tree_collapsed: HashSet<String> = services
            .load_ui_state("saved_queries_tree_expanded")
            .ok()
            .flatten()
            .and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
            .map(|v| v.into_iter().collect())
            .unwrap_or_default();
        // 已保存查询树自定义排序：启动时从 tree_order 表加载，供新建 tab 使用
        let saved_query_tree_order: HashMap<String, i32> = services
            .list_tree_order()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let mut app = Self {
            runtime,
            services,
            connections,
            roots_by_connection: HashMap::new(),
            children_by_node: HashMap::new(),
            expanded_nodes: HashSet::new(),
            saved_query_tree_collapsed,
            saved_query_tree_order,
            selected_tree_item: None,
            selected_connection,
            search_keyword: String::new(),
            committed_search: String::new(),
            search_field_focused: false,
            pre_search_expanded: None,
            tabs: vec![WorkspaceTab::Dashboard],
            active_tab: 0,
            status_message: tr!("就绪").into(),
            status_level: StatusLevel::Normal,
            sidebar_width,
            files_panel_collapsed: false,
            files_panel_width: 240.0,
            files_root: None,
            files_selected: None,
            files_expanded: HashSet::new(),
            files_dir_children: HashMap::new(),
            file_bindings: HashMap::new(),
            file_conflict: None,
            last_active_tab_for_flush: 0,
            files_panel_focused: false,
            files_clipboard: Vec::new(),
            files_entry_dialog: None,
            files_delete_confirm: None,
            ddl_panel_default_expanded,
            is_connection_dialog_open: false,
            editing_connection_id: None,
            connection_form: ConnectionFormState::default(),
            use_dark_theme,
            theme: ui_theme::Theme::new(use_dark_theme, dark_variant, light_variant),
            dark_variant,
            light_variant,
            zoom_factor,
            icon_texture: None,
            pending_connection_tree: Vec::new(),
            pending_query_executions: HashMap::new(),
            pending_refresh_active_table: None,
            sidebar_has_focus: false,
            sidebar_enter_pressed: false,
            sidebar_esc_pressed: false,
            sidebar_active_only: false,
            sidebar_collapsed,
            active_connections: HashMap::new(),
            sidebar_drag_source: None,
            sidebar_drag_y: 0.0,
            node_drag_source: None,
            pending_delete_confirmation: None,
            pending_saved_query_dialog: None,
            pending_saved_query_delete: None,
            pending_batch_save: false,
            pending_query_batch_save: false,
            batch_save_error: None,
            batch_save_saving: false,
            pending_batch_save_result: Vec::new(),
            tab_drag_source: None,
            tab_drag_target: None,
            scroll_tabs_to_end: false,
            is_scrolling_tabs: false,
            tab_scroll_offset: 0.0,
            tab_back_stack: Vec::new(),
            tab_forward_stack: Vec::new(),
            database_cache: HashMap::new(),
            pending_table_preview: Vec::new(),
            pending_table_summary: Vec::new(),
            pending_schema_summary: Vec::new(),
            pending_routine_summary: Vec::new(),
            pending_routine_definition: HashMap::new(),
            pending_ddl_load: HashMap::new(),
            pending_file_load: None,
            pending_query_history: None,
            generate_data_receiver: None,
            generate_data_cancel: None,
            generate_data_tab_id: None,
            pending_query_definition: Vec::new(),
            pending_edit_context_resolve: Vec::new(),
            pending_query_library: Vec::new(),
            query_library_epoch: 0,
            pending_files_scan: None,
            pending_query_edit_context: None,
            pending_autocomplete_columns: Vec::new(),
            pending_column_prefetch: Vec::new(),
            prefetched_databases: HashSet::new(),
            pending_schema_load: Vec::new(),
            schema_load_attempted: HashSet::new(),
            pending_metadata_cache_load: Vec::new(),
            pending_query_batch_save_result: Vec::new(),
            pending_structure_sql: Vec::new(),
            pending_table_mutation: Vec::new(),
            schema_cache: SchemaCache::new(),
            autocomplete_usage: AutocompleteUsageMemory::default(),
            cache_loaded_connections: HashSet::new(),
            loading_autocomplete_columns: HashSet::new(),
            connection_test_result: None,
            pending_test_connection: None,
            pending_database_list: Vec::new(),
            loading_connections: HashSet::new(),
            loading_nodes: HashSet::new(),
            sidebar_locate_node: None,
            pending_node_children: Vec::new(),
            ddl_input_dialog: None,
            config_passphrase_dialog: None,
            ddl_pending_delete: None,
            ddl_pending_action: None,
            pending_delete_connection: None,
            tree_rename: None,
            pending_create_table: None,
            sql_dump_task: None,
            pending_update_check: None,
            update_state: None,
            update_download_rx: None,
            update_dismissed: false,
            last_update_check: None,
            is_shortcuts_open: false,
            is_log_window_open: false,
            is_scroll_speed_open: false,
            is_recent_tabs_open: false,
            recent_tabs: Vec::new(),
            recent_tabs_popup_rect: None,
            filter_history: HashMap::new(),
            sort_history: HashMap::new(),
            is_filter_history_open: false,
            is_sort_history_open: false,
            filter_history_popup_rect: None,
            sort_history_popup_rect: None,
            scroll_speed,
            log_buffer,
            menu_event_rx,
            native_menu,
            native_menu_initialized: false,
            menu_file,
            menu_view,
            menu_settings,
            menu_tools,
            menu_slow_query,
            menu_shortcuts,
            menu_log,
            menu_lang,
            menu_scroll_speed,
            menu_theme,
            menu_tab_back,
            menu_tab_forward,
            menu_recent_tabs,
            menu_ai,
            menu_ai_settings,
            menu_new_connection,
            menu_new_query,
            menu_import,
            menu_export,
            menu_about,
            menu_quit,
            is_ai_settings_open: false,
            ai_settings_form,
            ai_model_store,
            ai_settings_editing_index: 0,
            pending_ai_test: None,
            locale,
            frame_count: 0,
            last_cache_stats_log: None,
        };

        // 加载右侧文件面板设置（根目录、宽度、折叠状态、文件→连接/库绑定）
        if let Ok(Some(v)) = app.services.load_ui_state("files_panel_collapsed") {
            app.files_panel_collapsed = v == "1";
        }
        if let Ok(Some(v)) = app.services.load_ui_state("files_panel_width") {
            if let Ok(width) = v.parse::<f32>() {
                app.files_panel_width = width.clamp(180.0, 720.0);
            }
        }
        if let Ok(Some(v)) = app.services.load_ui_state("files_root") {
            let path = std::path::PathBuf::from(v);
            if path.is_dir() {
                app.files_root = Some(path);
            }
        }
        app.file_bindings = load_versioned_json(&app.services, "file_bindings");

        // 加载最近打开的标签页
        app.recent_tabs = load_versioned_json(&app.services, "recent_tabs");
        // 修正旧数据：将 saved_query_id 为空但标题匹配的条目关联到已保存查询
        if let Ok(all_saved) = app.services.list_all_saved_queries() {
            for entry in app.recent_tabs.iter_mut() {
                if let RecentTabEntry::Query { saved_query_id: sqid @ None, connection_id, title, .. } = entry {
                    if is_default_query_title(title) { continue; }
                    if let Some(matched) = all_saved.iter().find(|s| {
                        s.title == *title && connection_id.as_deref() == Some(&s.connection_id)
                    }) {
                        *sqid = Some(matched.id.clone());
                    }
                }
            }
        }
        // 移除空 SQL 的查询条目
        app.recent_tabs.retain(|e| match e {
            RecentTabEntry::Query { sql, .. } => !sql.trim().is_empty(),
            _ => true,
        });

        // 加载数据页筛选/排序历史
        app.filter_history = load_versioned_json(&app.services, "table_filter_history");
        app.sort_history = load_versioned_json(&app.services, "table_sort_history");

        // 启动后台更新检查
        {
            let (tx, rx) = mpsc::channel();
            let handle = app.runtime.handle().clone();
            handle.spawn(async move {
                let result = check_for_update().await;
                let _ = tx.send(result);
            });
            app.pending_update_check = Some(rx);
            app.last_update_check = Some(Instant::now());
        }

        app
    }

    

    

    

    

    

    

    



    

    

    

    

    







    

    

    

    

    



    

    

    



    

    

    



    





    

    

    

    

    

    





    



    

    



    



    

    

    



    



    





    

    



    

    // ===== 右侧文件面板 =====

    





    



    

    

    







    

    

    







    

    

    







    

    





    






    



    

    



    

    



    

    

    





    

    

    



    

    

    

    

    

    

    

    

    



    



    



    

    

    

    

    

    



    

    

    

    

    

    

    

    



    

    

    

    

    









    

    



    

    

    

    

    

    

    

    

    

    

    

    

    

    



    

    

    

    

    

    

    

    

    

    // ── DDL 对话框 ──

    

    

    

    

    

    

    

    

    



    



    

    

    

    







    

    

    

    

    

    

    
}

async fn check_for_update() -> Option<UpdateInfo> {
    let local = semver::Version::parse(env!("CARGO_PKG_VERSION")).ok()?;
    tracing::info!("检查更新: 当前版本 {}", local);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .ok()?;
    let resp = match client
        .get("https://api.github.com/repos/fudongri/freedb/releases/latest")
        .header("User-Agent", "freedb")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("检查更新失败: {}", e);
            return None;
        }
    };
    let json: serde_json::Value = match resp.json().await {
        Ok(j) => j,
        Err(e) => {
            tracing::error!("解析更新信息失败: {}", e);
            return None;
        }
    };
    let tag = json["tag_name"].as_str()?;
    let remote = semver::Version::parse(tag).ok()?;
    tracing::info!("远程版本: {}", remote);
    if remote > local {
        let assets: Vec<ReleaseAsset> = json["assets"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| {
                        Some(ReleaseAsset {
                            name: a["name"].as_str()?.to_string(),
                            download_url: a["browser_download_url"].as_str()?.to_string(),
                            size: a["size"].as_u64().unwrap_or(0),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        for asset in &assets {
            tracing::info!("可用资源: {} ({} 字节) - {}", asset.name, asset.size, asset.download_url);
        }
        Some(UpdateInfo {
            version: tag.to_string(),
            url: json["html_url"].as_str()?.to_string(),
            assets,
        })
    } else {
        tracing::info!("已是最新版本");
        None
    }
}

fn select_update_asset(info: &UpdateInfo) -> Option<&ReleaseAsset> {
    #[cfg(target_os = "macos")]
    {
        info.assets.iter().find(|a| a.name.ends_with(".dmg"))
    }
    #[cfg(target_os = "windows")]
    {
        // NSIS 安装器支持覆盖安装，便携版用户也可用
        info.assets.iter().find(|a| a.name.contains("-setup.exe"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = info;
        None
    }
}

#[cfg(target_os = "windows")]
fn is_nsis_install() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join("uninstall.exe").exists()))
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn find_macos_app_bundle() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut path = exe.as_path();
    loop {
        if path.extension().map_or(false, |e| e == "app") {
            return Some(path.to_path_buf());
        }
        path = path.parent()?;
    }
}

fn update_download_path() -> std::path::PathBuf {
    #[cfg(target_os = "macos")]
    { std::env::temp_dir().join("freedb_update.dmg") }
    #[cfg(target_os = "windows")]
    { std::env::temp_dir().join("freedb_update.exe") }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    { std::env::temp_dir().join("freedb_update") }
}

async fn download_update(
    url: &str,
    checksum_url: Option<&str>,
    file_path: &std::path::Path,
    tx: std::sync::mpsc::Sender<UpdateEvent>,
) {
    tracing::info!("开始下载更新: {}", url);
    tracing::info!("保存到: {}", file_path.display());
    let result = async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|e| {
                tracing::error!("创建 HTTP 客户端失败: {}", e);
                e.to_string()
            })?;
        let resp = client
            .get(url)
            .header("User-Agent", "freedb")
            .send()
            .await
            .map_err(|e| {
                tracing::error!("发送下载请求失败: {} (URL: {})", e, url);
                tr!("网络错误: {}", e).to_string()
            })?;
        tracing::info!("下载响应状态: {}, 最终 URL: {}", resp.status(), resp.url());
        if !resp.status().is_success() {
            tracing::error!("下载失败: HTTP {}", resp.status().as_u16());
            return Err(tr!("下载失败: HTTP {}", resp.status().as_u16()).to_string());
        }
        let total = resp.content_length().unwrap_or(0);
        tracing::info!("文件大小: {} 字节", total);
        let mut stream = resp.bytes_stream();
        let mut file = tokio::fs::File::create(file_path)
            .await
            .map_err(|e| {
                tracing::error!("创建临时文件失败: {}", e);
                tr!("无法创建临时文件: {}", e).to_string()
            })?;
        let mut downloaded: u64 = 0;
        use futures_util::StreamExt;
        while let Some(chunk_result) = stream.next().await {
            let chunk = chunk_result.map_err(|e| {
                tracing::error!("下载数据块失败: {}", e);
                tr!("下载中断: {}", e).to_string()
            })?;
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
                .await
                .map_err(|e| {
                    tracing::error!("写入文件失败: {}", e);
                    tr!("写入文件失败: {}", e).to_string()
                })?;
            downloaded += chunk.len() as u64;
            let _ = tx.send(UpdateEvent::Progress { downloaded, total });
        }
        tracing::info!("下载完成: {} 字节 -> {}", downloaded, file_path.display());
        verify_update_checksum(&client, file_path, checksum_url).await?;
        Ok(file_path.to_path_buf())
    }.await;
    if let Err(ref e) = result {
        tracing::error!("更新下载失败: {}", e);
    }
    let _ = tx.send(UpdateEvent::Done(result));
}

/// 校验更新包：发布方提供 `<资源>.sha256` 时必须匹配；未提供则只记录告警。
async fn verify_update_checksum(
    client: &reqwest::Client,
    file_path: &std::path::Path,
    checksum_url: Option<&str>,
) -> Result<(), String> {
    use sha2::{Digest, Sha256};

    let Some(checksum_url) = checksum_url else {
        return Ok(());
    };
    let text = client
        .get(checksum_url)
        .header("User-Agent", "freedb")
        .send()
        .await
        .map_err(|error| tr!("获取校验和失败: {}", error).to_string())?
        .error_for_status()
        .map_err(|error| tr!("获取校验和失败: {}", error).to_string())?
        .text()
        .await
        .map_err(|error| tr!("读取校验和失败: {}", error).to_string())?;
    let expected = text
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(tr!("校验和格式非法，已放弃安装").to_string());
    }
    let path = file_path.to_path_buf();
    let actual = tokio::task::spawn_blocking(move || -> Result<String, String> {
        use std::io::Read;
        let mut file = std::fs::File::open(&path)
            .map_err(|error| tr!("读取更新包失败: {}", error).to_string())?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = file
                .read(&mut buffer)
                .map_err(|error| tr!("读取更新包失败: {}", error).to_string())?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        Ok(format!("{:x}", hasher.finalize()))
    })
    .await
    .map_err(|error| tr!("校验任务失败: {}", error).to_string())??;
    if actual != expected {
        let _ = std::fs::remove_file(file_path);
        return Err(tr!("更新包校验失败：文件可能被篡改，已删除下载内容").to_string());
    }
    tracing::info!("更新包校验通过");
    Ok(())
}

#[cfg(target_os = "macos")]
fn apply_update_and_restart(dmg_path: &std::path::Path) -> Result<(), String> {
    use std::process::Command;
    let mount_point = "/Volumes/FreeDB_Update";
    let dmg_str = dmg_path.to_str().ok_or("Invalid path")?;

    let status = Command::new("hdiutil")
        .args(["attach", dmg_str, "-nobrowse", "-mountpoint", mount_point])
        .status()
        .map_err(|e| tr!("挂载 DMG 失败: {}", e).to_string())?;
    if !status.success() {
        return Err(tr!("挂载 DMG 失败").to_string());
    }

    let app_path = find_macos_app_bundle()
        .unwrap_or_else(|| std::path::PathBuf::from("/Applications/FreeDB.app"));
    let backup_path = app_path.with_extension("app.old");
    let _ = std::fs::remove_dir_all(&backup_path);
    if app_path.exists() {
        std::fs::rename(&app_path, &backup_path)
            .map_err(|e| tr!("无法备份旧版本: {}", e).to_string())?;
    }

    let src_app = format!("{}/FreeDB.app", mount_point);
    let status = Command::new("cp")
        .args(["-R", &src_app, app_path.to_str().unwrap_or("/Applications/FreeDB.app")])
        .status()
        .map_err(|e| tr!("复制应用失败: {}", e).to_string())?;
    if !status.success() {
        let _ = std::fs::rename(&backup_path, &app_path);
        return Err(tr!("复制应用失败").to_string());
    }

    let _ = Command::new("xattr").args(["-cr", app_path.to_str().unwrap_or("")]).status();
    let _ = Command::new("hdiutil").args(["detach", mount_point, "-force"]).status();
    let _ = std::fs::remove_dir_all(&backup_path);
    let _ = std::fs::remove_file(dmg_path);

    let _ = Command::new("open").args(["-n", app_path.to_str().unwrap_or("")]).spawn();
    std::process::exit(0);
}

#[cfg(target_os = "windows")]
fn apply_update_and_restart(exe_path: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;

    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            lpOperation: *const u16,
            lpFile: *const u16,
            lpParameters: *const u16,
            lpDirectory: *const u16,
            nShowCmd: i32,
        ) -> *mut core::ffi::c_void;
    }

    const SW_SHOWNORMAL: i32 = 1;

    fn to_wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
    }

    // 去除 Zone.Identifier（Mark of the Web），防止 Windows SmartScreen 静默拦截安装器
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &format!(
            "Unblock-File -Path '{}'; Remove-Item -Path '{}:Zone.Identifier' -ErrorAction SilentlyContinue",
            exe_path.display(), exe_path.display()
        )])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();

    let file_w = to_wide(exe_path);
    let verb_w = to_wide("runas");
    let params_w = if is_nsis_install() {
        to_wide("/S")
    } else if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        to_wide(format!("/S /D={}", dir.display()))
    } else {
        to_wide("/S")
    };
    let dir_w = std::env::current_exe().ok()
        .and_then(|p| p.parent().map(|d| to_wide(d)))
        .unwrap_or_else(|| to_wide(""));

    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb_w.as_ptr(),
            file_w.as_ptr(),
            params_w.as_ptr(),
            dir_w.as_ptr(),
            SW_SHOWNORMAL,
        )
    };

    // ShellExecuteW 返回值 <= 32 表示失败
    if ret as usize <= 32 {
        return Err(tr!("启动安装程序失败（UAC 提权被拒绝或取消）").to_string());
    }

    std::process::exit(0);
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn apply_update_and_restart(_path: &std::path::Path) -> Result<(), String> {
    Err(tr!("自动更新暂不支持此平台").to_string())
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

/// 根据 SQL 首个关键字推断语句类型
fn sql_statement_type(sql: &str) -> &'static str {
    let first = sql.trim_start().chars().next().unwrap_or(' ');
    if !first.is_ascii_alphabetic() {
        return tr!("其他");
    }
    let upper = sql.trim_start().to_uppercase();
    let kw = upper.split_whitespace().next().unwrap_or("");
    match kw {
        "SELECT" | "WITH" | "SHOW" | "EXPLAIN" | "DESCRIBE" | "DESC" | "PRAGMA" => tr!("查询"),
        "INSERT" | "REPLACE" | "LOAD" => tr!("新增"),
        "UPDATE" => tr!("更新"),
        "DELETE" | "TRUNCATE" => tr!("删除"),
        "CREATE" | "ALTER" | "DROP" | "RENAME" | "USE" | "SET" | "GRANT" | "REVOKE" | "LOCK" | "UNLOCK" | "ANALYZE" | "OPTIMIZE" | "FLUSH" | "COMMIT" | "ROLLBACK" | "BEGIN" | "START" => tr!("DDL/管理"),
        _ => tr!("其他"),
    }
}

/// 文本输入控件的原生失焦行为（搜索/筛选输入框、SQL 编辑器通用）。
///
/// 应用全局把 `surrender_focus_on` 设为 `Never`（只有明确请求才交焦点），
/// 因此点击控件外部不会自动交出键盘焦点，选中文字会一直蓝着。本函数把
/// 该控件拉回原生语义：
/// 1. 本帧有点击且落在控件外（`inside_rect` 用于把控件视觉整体视作“内部”，
///    如编辑器含行号 gutter 与滚动条的区域）→ 主动交出键盘焦点；
/// 2. 失焦时把选区折叠回主光标（egui 失焦后仍会继续绘制选中高亮，
///    不折叠文字就永远蓝着；折叠成单点后高亮消失，光标位置得以保留）。
/// 再次点击/键入时光标按正常交互重建。
fn release_text_edit_on_outside_click(
    ui: &egui::Ui,
    response: &egui::Response,
    inside_rect: Option<egui::Rect>,
) {
    if response.has_focus() {
        let pointer_hover = ui.input(|i| i.pointer.hover_pos());
        let inside = response.hovered()
            || pointer_hover
                .is_some_and(|pos| inside_rect.is_some_and(|rect| rect.contains(pos)));
        let clicked_elsewhere = ui.input(|i| i.pointer.any_click()) && !inside;
        if clicked_elsewhere {
            response.surrender_focus();
        }
    }
    if response.lost_focus() {
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), response.id) {
            if let Some(range) = state.cursor.char_range() {
                if !range.is_empty() {
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(range.primary)));
                    state.store(ui.ctx(), response.id);
                    ui.ctx().request_repaint();
                }
            }
        }
    }
}






impl eframe::App for DesktopApp {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        let theme = ui_theme::Theme::new(visuals.dark_mode, self.dark_variant, self.light_variant);
        theme.colors.sidebar_bg.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // 首帧即把窗口设为最大化。Windows 上用 ShowWindow(SW_MAXIMIZE)，
        // 窗口还在 hidden 状态时执行无闪烁且系统自动处理边框补偿。
        // macOS 上用 ViewportCommand。
        self.frame_count += 1;
        if self.frame_count == 1 {
            #[cfg(target_os = "windows")]
            {
                use raw_window_handle::HasWindowHandle;
                if let Ok(handle) = frame.window_handle() {
                    if let raw_window_handle::RawWindowHandle::Win32(h) = handle.as_raw() {
                        let hwnd = h.hwnd.get() as isize;
                        unsafe {
                            unsafe extern "system" {
                                fn ShowWindow(hwnd: isize, nCmdShow: i32) -> i32;
                            }
                            // SW_MAXIMIZE = 3，窗口还在 hidden 状态，无闪烁
                            ShowWindow(hwnd, 3);
                        }
                    }
                }
            }
            #[cfg(target_os = "macos")]
            {
                use raw_window_handle::HasWindowHandle;
                if let Ok(handle) = frame.window_handle() {
                    if let raw_window_handle::RawWindowHandle::AppKit(h) = handle.as_raw() {
                        unsafe {
                            let ns_view = h.ns_view.as_ptr() as *mut objc2_app_kit::NSView;
                            let view = objc2::rc::Retained::retain(ns_view).unwrap();
                            if let Some(window) = view.window() {
                                window.setMovable(false);
                            }
                        }
                    }
                }
            }
            #[cfg(not(target_os = "windows"))]
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }

        // 缩短悬停提示延迟
        ctx.style_mut(|s| s.interaction.tooltip_delay = 0.1);

        // 延迟初始化原生菜单栏：winit 启动时会创建默认菜单，
        // 必须在第一帧 update() 时才挂载我们的菜单，否则会被覆盖。
        if !self.native_menu_initialized {
            if let Some(ref menu) = self.native_menu {
                #[cfg(target_os = "macos")]
                {
                    tracing::info!("正在初始化原生菜单栏...");
                    menu.init_for_nsapp();
                    self.native_menu_initialized = true;
                    tracing::info!("原生菜单栏初始化完成");
                    // 菜单挂载后才能设置选中状态（NSMenuItem 此时才注册）
                    let active_id = if self.use_dark_theme {
                        match self.dark_variant {
                            ui_theme::DarkVariant::Standard => "主题_深色",
                            ui_theme::DarkVariant::Cool => "主题_深色_冷调",
                            ui_theme::DarkVariant::Soft => "主题_深色_柔和",
                            ui_theme::DarkVariant::Warm => "主题_深色_暖调",
                            ui_theme::DarkVariant::Layered => "主题_深色_层次",
                        }
                    } else {
                        match self.light_variant {
                            ui_theme::LightVariant::Standard => "主题_浅色",
                            ui_theme::LightVariant::Warm => "主题_浅色_暖调",
                            ui_theme::LightVariant::Cool => "主题_浅色_冷调",
                            ui_theme::LightVariant::EyeCare => "主题_浅色_护眼",
                            ui_theme::LightVariant::SoftGray => "主题_浅色_柔灰",
                        }
                    };
                    self.set_active_theme_menu(active_id);
                }
                #[cfg(target_os = "windows")]
                {
                    use raw_window_handle::HasWindowHandle;
                    use muda::ContextMenu;
                    if let Ok(handle) = frame.window_handle() {
                        if let raw_window_handle::RawWindowHandle::Win32(h) = handle.as_raw() {
                            let hwnd = h.hwnd.get() as isize;
                            unsafe {
                                menu.init_for_hwnd(hwnd);
                                menu.attach_menu_subclass_for_hwnd(hwnd);
                            }
                            self.native_menu_initialized = true;
                            tracing::info!("原生菜单栏初始化完成 (Windows)");
                            // 菜单挂载后设置主题选中状态
                            let active_id = if self.use_dark_theme {
                                match self.dark_variant {
                                    ui_theme::DarkVariant::Standard => "主题_深色",
                                    ui_theme::DarkVariant::Cool => "主题_深色_冷调",
                                    ui_theme::DarkVariant::Soft => "主题_深色_柔和",
                                    ui_theme::DarkVariant::Warm => "主题_深色_暖调",
                                    ui_theme::DarkVariant::Layered => "主题_深色_层次",
                                }
                            } else {
                                match self.light_variant {
                                    ui_theme::LightVariant::Standard => "主题_浅色",
                                    ui_theme::LightVariant::Warm => "主题_浅色_暖调",
                                    ui_theme::LightVariant::Cool => "主题_浅色_冷调",
                                    ui_theme::LightVariant::EyeCare => "主题_浅色_护眼",
                                    ui_theme::LightVariant::SoftGray => "主题_浅色_柔灰",
                                }
                            };
                            self.set_active_theme_menu(active_id);
                        }
                    }
                }
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                {
                    self.native_menu_initialized = true;
                }
            } else {
                tracing::warn!("native_menu 为 None");
            }
        }

        self.poll_menu_events();
        self.poll_files_scan();
        self.poll_background_tasks();
        if self.sql_dump_task.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        self.poll_ddl_pending_action();
        self.poll_tree_rename();
        self.poll_create_table();
        self.poll_generate_data();
        self.poll_ai_streaming();
        self.maybe_request_autocomplete_columns_for_active_query();
        self.ensure_schema_tables_for_active_query();
        self.maybe_prefetch_active_database_columns();

        // Two-phase refresh: first frame shows "正在刷新", next frame does the work
        if let Some(reload_definition) = self.pending_refresh_active_table.take() {
            self.refresh_active_table_preview(reload_definition);
            ctx.request_repaint();
        }

        let needs_fast_repaint = !self.pending_connection_tree.is_empty()
            || !self.pending_query_executions.is_empty()
            || !self.pending_database_list.is_empty()
            || self.ddl_pending_action.is_some()
            || self.pending_update_check.is_some()
            || self.update_download_rx.is_some()
            || !self.pending_table_summary.is_empty()
            || !self.pending_schema_summary.is_empty()
            || !self.pending_autocomplete_columns.is_empty()
            || !self.pending_query_batch_save_result.is_empty()
            || !self.pending_structure_sql.is_empty()
            || !self.pending_table_mutation.is_empty()
            || self.tabs.iter().any(|t| matches!(t, WorkspaceTab::Table(t) if t.generate_data_running))
            || self.tabs.iter().any(|t| matches!(t, WorkspaceTab::TableSummary(ts) if ts.stats_loading))
            || matches!(
                self.tabs.get(self.active_tab),
                Some(WorkspaceTab::Query(t)) if t.ai_is_streaming
            );
        if needs_fast_repaint {
            // 后台任务进行中时主动请求后续帧，避免必须等鼠标再次移动才显示结果。
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if !self.pending_column_prefetch.is_empty()
            || !self.pending_metadata_cache_load.is_empty()
            // 后台标签页的 AI 流也要继续消费，避免 channel 里无限堆积；
            // 用 120ms 而不是 16ms，避免后台生成把 CPU 打满。
            || self
                .tabs
                .iter()
                .any(|t| matches!(t, WorkspaceTab::Query(t) if t.ai_is_streaming))
        {
            // 预取/缓存回填属于后台慢任务，没必要 60fps 轮询，降低空闲时的 CPU 占用。
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        ctx.set_visuals(app_visuals(self.use_dark_theme, self.dark_variant, self.light_variant));
        ctx.memory_mut(|mem| mem.data.insert_temp(egui::Id::new("theme_variants"), (self.dark_variant, self.light_variant)));
        ctx.memory_mut(|mem| mem.data.insert_temp(egui::Id::new("font_sizes"), self.theme.fonts.clone()));
        let style = app_style(ctx.style().as_ref(), self.dark_variant, self.light_variant);
        ctx.set_style(style);
        ctx.set_zoom_factor(self.zoom_factor);
        // macOS 触控板发送 Point 事件，line_scroll_speed 对其无效；
        // 通过缩放 smooth_scroll_delta 统一调节所有滚动区域速度。
        let scale = self.scroll_speed;
        if (scale - 1.0).abs() > f32::EPSILON {
            ctx.input_mut(|input| {
                input.smooth_scroll_delta *= scale;
                input.raw_scroll_delta *= scale;
            });
        }

        let palette = mac_sidebar_palette(ctx.style().visuals.dark_mode, self.dark_variant, self.light_variant);
        let half_screen = ctx.viewport_rect().width() / 2.0;
        // 最近标签页弹窗：ESC 或点击外部关闭（在其他 ESC 处理之前）
        if self.is_recent_tabs_open {
            let escape = ctx.input_mut(|i| i.key_pressed(egui::Key::Escape));
            let clicked_outside = self.recent_tabs_popup_rect
                .map(|rect| {
                    ctx.input_mut(|i| {
                        i.pointer.any_released()
                            && !rect.contains(i.pointer.latest_pos().unwrap_or(egui::Pos2::ZERO))
                    })
                })
                .unwrap_or(false);
            if escape || clicked_outside {
                self.is_recent_tabs_open = false;
            }
        }
        // 筛选/排序历史弹窗：ESC 或点击外部关闭
        if self.is_filter_history_open {
            let escape = ctx.input_mut(|i| i.key_pressed(egui::Key::Escape));
            let clicked_outside = self.filter_history_popup_rect
                .map(|rect| {
                    ctx.input_mut(|i| {
                        i.pointer.any_released()
                            && !rect.contains(i.pointer.latest_pos().unwrap_or(egui::Pos2::ZERO))
                    })
                })
                .unwrap_or(false);
            if escape || clicked_outside {
                self.is_filter_history_open = false;
            }
        }
        if self.is_sort_history_open {
            let escape = ctx.input_mut(|i| i.key_pressed(egui::Key::Escape));
            let clicked_outside = self.sort_history_popup_rect
                .map(|rect| {
                    ctx.input_mut(|i| {
                        i.pointer.any_released()
                            && !rect.contains(i.pointer.latest_pos().unwrap_or(egui::Pos2::ZERO))
                    })
                })
                .unwrap_or(false);
            if escape || clicked_outside {
                self.is_sort_history_open = false;
            }
        }

        // 全局预消费 Enter/Esc：仅在侧边栏持有焦点（且搜索框无焦点）时才预消费，
        // 否则让 TextEdit (如 SQL 编辑器、侧边栏搜索框) 正常接收 Enter。
        let sidebar_focused = (self.sidebar_has_focus && !self.search_field_focused)
            || self.tree_rename.is_some();
        if sidebar_focused {
            self.sidebar_enter_pressed = ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                    || i.key_pressed(egui::Key::Enter)
            });
        } else {
            self.sidebar_enter_pressed = false;
        }
        if sidebar_focused {
            self.sidebar_esc_pressed = ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
            });
        } else {
            self.sidebar_esc_pressed = false;
        }
        // 文件面板：窗口重新获得焦点时刷新已展开目录；切换标签页时立即冲刷自动保存
        let window_focused = ctx.input(|input| input.focused);
        if window_focused && !self.files_panel_focused {
            // 目录扫描放到后台线程：SMB/NFS 断连时 read_dir 会阻塞到系统超时，
            // 在 UI 线程上做会让整个窗口冻结。
            self.files_refresh_open_dirs_async();
        }
        self.files_panel_focused = window_focused;
        if self.active_tab != self.last_active_tab_for_flush {
            let previous = self.last_active_tab_for_flush;
            self.flush_file_tab_at(previous);
            self.last_active_tab_for_flush = self.active_tab;
        }
        let mut pending_update_action: Option<UpdateAction> = None;
        let sidebar = if self.sidebar_collapsed {
            // 折叠状态：28px 窄竖条，点击展开。使用独立 id，避免覆盖展开面板
            // 的持久化宽度（同一 id 下窄条宽度会被存成面板宽度，展开时读回被钳到 180px）
            egui::SidePanel::left("sidebar-collapsed")
                .resizable(false)
                .exact_width(28.0)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(palette.sidebar_bg))
                .show(ctx, |ui| {
                    let palette = mac_ui_palette_from_ui(ui);
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(28.0, ui.available_height().max(28.0)),
                        egui::Sense::click(),
                    );
                    if response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if response.clicked() {
                        self.sidebar_collapsed = false;
                        let _ = self.services.save_ui_state("sidebar_collapsed", "0");
                    }
                    // 绘制展开图标（复用 layout.svg），放在窄条中央
                    egui::Image::new(egui::include_image!("../../assets/svg/layout.svg"))
                        .fit_to_exact_size(egui::vec2(16.0, 16.0))
                        .tint(palette.weak_text)
                        .paint_at(ui, egui::Rect::from_center_size(rect.center() + egui::vec2(0.0, 1.0), egui::vec2(16.0, 16.0)));
                })
        } else {
            egui::SidePanel::left("sidebar")
                .resizable(true)
                .default_width(self.sidebar_width)
                .min_width(180.0)
                .max_width(half_screen)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(palette.sidebar_bg).inner_margin(egui::Margin { left: 0, right: 0, top: 28, bottom: 0 }))
                .show(ctx, |ui| self.render_sidebar(ui, &mut pending_update_action))
        };
        // macOS: 在侧边栏顶部标题栏区域支持窗口拖拽
        #[cfg(target_os = "macos")]
        {
            let sidebar_rect = sidebar.response.rect;
            let drag_zone = egui::Rect::from_min_size(
                sidebar_rect.min,
                egui::vec2(sidebar_rect.width() - 6.0, 28.0),
            );
            if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
                if drag_zone.contains(pos) && ctx.input(|i| i.pointer.primary_pressed()) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            }
        }
        match pending_update_action {
            Some(UpdateAction::StartDownload) => {
                if let Some(UpdateState::Available(ref info)) = self.update_state {
                    let info_clone = UpdateInfo {
                        version: info.version.clone(),
                        url: info.url.clone(),
                        assets: info.assets.iter().map(|a| ReleaseAsset {
                            name: a.name.clone(),
                            download_url: a.download_url.clone(),
                            size: a.size,
                        }).collect(),
                    };
                    self.start_update_download(&info_clone);
                }
            }
            Some(UpdateAction::Apply) => self.apply_downloaded_update(),
            Some(UpdateAction::Retry) => self.retry_update(),
            None => {}
        }
        if !self.sidebar_collapsed {
            self.sidebar_width = sidebar.response.rect.width().clamp(180.0, half_screen);
        }
        if ctx.input(|input| input.pointer.any_pressed()) && !sidebar.response.hovered() {
            self.sidebar_has_focus = false;
        }
        // --- keyboard shortcut: Cmd+C ---
        // Use Event::Copy so it works even when TextEdit consumes the key event first
        let mut cmd_c = ctx.input(|input| input.events.iter().any(|e| matches!(e, egui::Event::Copy)));
        // Also check raw shortcut (for sidebar case, or when TextEdit doesn't have focus)
        if !cmd_c {
            cmd_c = ctx.input_mut(|input| {
                input.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::C,
                )) || (input.modifiers.command && input.key_pressed(egui::Key::C))
            });
        }
        if cmd_c {
            if self.copy_summary_selected_names(ctx) {
                // 表信息页：复制选中表名
            } else if self.sidebar_has_focus && self.selected_tree_item.is_some() {
                let _ = self.copy_selected_sidebar_item(ctx);
            } else if !self.sidebar_has_focus {
                // 矩形选区优先
                if self.has_cell_selection() {
                    self.copy_cells_to_clipboard(ctx);
                } else {
                    self.copy_selected_columns(ctx);
                }
            }
        }

        // --- keyboard shortcut: Cmd+F (上下文感知：编辑器查找 / 结果表格搜索) ---
        let cmd_f = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::F,
            )) || (input.modifiers.command && input.key_pressed(egui::Key::F))
        });
        if cmd_f && !self.sidebar_has_focus {
            // 通过上一帧的焦点状态判断用户意图：
            // 编辑器有焦点 → 编辑器查找栏；否则 → 结果表格搜索栏
            let editor_has_focus = self
                .tabs
                .get(self.active_tab)
                .and_then(|tab| match tab {
                    WorkspaceTab::Query(q) => {
                        let editor_id = egui::Id::from(format!("query-editor-{}", q.id));
                        Some(ctx.memory(|m| m.has_focus(editor_id)))
                    }
                    _ => None,
                })
                .unwrap_or(false);

            match self.tabs.get_mut(self.active_tab) {
                Some(WorkspaceTab::Query(tab)) => {
                    if editor_has_focus {
                        // 关闭结果搜索栏，打开编辑器查找栏
                        tab.search.open = false;
                        tab.find.open = true;
                        tab.find.request_focus = true;
                        if let Some(range) = tab.cursor_range {
                            if !range.is_empty() {
                                tab.find.find_text = range.slice_str(&tab.sql).to_string();
                                tab.find.recompute(&tab.sql);
                            }
                        }
                    } else {
                        // 关闭编辑器查找栏，打开结果表格搜索栏
                        tab.find.open = false;
                        tab.find.find_text.clear();
                        tab.find.matches.clear();
                        tab.find.error_message.clear();
                        tab.find.show_replace = false;
                        tab.search.open = true;
                        tab.search.request_focus = true;
                    }
                }
                Some(WorkspaceTab::Table(tab)) => {
                    tab.search.open = true;
                    tab.search.request_focus = true;
                }
                _ => {}
            }
        }

        // Cmd+Shift+H or Cmd+Option+F: 打开查找+替换
        let cmd_opt_f = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND | egui::Modifiers::ALT,
                egui::Key::F,
            )) || (input.modifiers.command && input.modifiers.alt && input.key_pressed(egui::Key::F))
        });
        let cmd_shift_h = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                egui::Key::H,
            )) || (input.modifiers.command && input.modifiers.shift && input.key_pressed(egui::Key::H))
        });
        if (cmd_opt_f || cmd_shift_h) && !self.sidebar_has_focus {
            if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                tab.find.open = true;
                tab.find.show_replace = true;
                tab.find.request_focus = true;
                if let Some(range) = tab.cursor_range {
                    if !range.is_empty() {
                        tab.find.find_text = range.slice_str(&tab.sql).to_string();
                        tab.find.recompute(&tab.sql);
                    }
                }
            }
        }

        // Check if autocomplete popup is visible in the active query tab
        let autocomplete_visible = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| match tab {
                WorkspaceTab::Query(q) => Some(q.autocomplete.visible),
                _ => None,
            })
            .unwrap_or(false);

        // ESC: dismiss autocomplete popup first, then clear column/row selection
        // Skip when any confirmation dialog is open (dialog handles Esc itself)
        // Also skip when table has pending cell changes (cancel button handles Esc)
        let has_table_pending = matches!(
            self.tabs.get(self.active_tab),
            Some(WorkspaceTab::Table(tab)) if !tab.pending_cell_changes.is_empty()
                || tab.editing_cell.as_ref().map_or(false, |e| e.value != e.original_value || e.is_null != e.original_is_null)
        );
        let has_query_pending = matches!(
            self.tabs.get(self.active_tab),
            Some(WorkspaceTab::Query(tab)) if tab.edit_context.as_ref().map_or(false, |ctx| {
                !ctx.pending_cell_changes.is_empty()
                    || ctx.editing_cell.as_ref().map_or(false, |e| e.value != e.original_value || e.is_null != e.original_is_null)
            })
        );
        let dialog_open = self.pending_delete_confirmation.is_some()
            || self.pending_saved_query_delete.is_some()
            || self.pending_batch_save
            || self.pending_query_batch_save
            || has_table_pending
            || has_query_pending;
        let esc_pressed = if dialog_open {
            false
        } else {
            ctx.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    || input.key_pressed(egui::Key::Escape)
            })
        };
        if esc_pressed {
            // Close editor find bar first, then table search bar
            let mut handled = false;
            match self.tabs.get_mut(self.active_tab) {
                Some(WorkspaceTab::Query(tab)) if tab.find.open => {
                    tab.find.open = false;
                    tab.find.find_text.clear();
                    tab.find.replace_text.clear();
                    tab.find.matches.clear();
                    tab.find.error_message.clear();
                    tab.find.show_replace = false;
                    handled = true;
                }
                _ => {}
            }
            if !handled {
                // Close table search bar if open
                let search_was_open = match self.tabs.get_mut(self.active_tab) {
                    Some(WorkspaceTab::Query(tab)) if tab.search.open => {
                        tab.search.open = false;
                        tab.search.keyword.clear();
                        tab.search.committed_keyword.clear();
                        tab.search.matches.clear();
                        tab.search.current_index = 0;
                        true
                    }
                    Some(WorkspaceTab::Table(tab)) if tab.search.open => {
                        tab.search.open = false;
                        tab.search.keyword.clear();
                        tab.search.committed_keyword.clear();
                        tab.search.matches.clear();
                        tab.search.current_index = 0;
                        true
                    }
                    _ => false,
                };
                if !search_was_open {
                    // 清除矩形选区
                    let selection_cleared = match self.tabs.get_mut(self.active_tab) {
                        Some(WorkspaceTab::Table(tab)) if tab.cell_selection_anchor.is_some() => {
                            // 撤销已同步到 pending_cell_changes 的变更
                            if let Some(preview) = tab.preview.as_ref() {
                                let columns: Vec<String> = preview.columns.clone();
                                revert_cell_selection_pending(tab, &columns);
                            }
                            clear_table_cell_selection(tab);
                            true
                        }
                        Some(WorkspaceTab::Query(tab)) if tab.result_selections.get(tab.selected_result_index).map_or(false, |s| s.cell_selection_anchor.is_some()) => {
                            let sel = &mut tab.result_selections[tab.selected_result_index];
                            if let Some(ref mut edit) = tab.edit_context {
                                if let Some(ref result) = tab.result {
                                    let columns = result.columns.clone();
                                    revert_query_cell_selection_pending(
                                        sel.cell_selection_anchor, sel.cell_selection_current,
                                        &columns, &mut edit.pending_cell_changes,
                                    );
                                }
                            }
                            sel.cell_selection_anchor = None;
                            sel.cell_selection_current = None;
                            sel.cell_selection_typing = false;
                            sel.cell_selection_input.clear();
                            sel.cell_selection_is_null = false;
                            true
                        }
                        _ => false,
                    };
                    if !selection_cleared {
                        if autocomplete_visible {
                            if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                                tab.autocomplete.dismiss();
                                tab.editor_focus_requested = true;
                            }
                        } else if !self.sidebar_has_focus {
                            self.clear_column_and_row_selection();
                        }
                    }
                }
            }
        }

        // Click outside autocomplete popup → dismiss it
        if autocomplete_visible {
            let clicked = ctx.input(|i| i.pointer.any_released());
            if clicked {
                let click_pos = ctx.input(|i| i.pointer.interact_pos());
                let outside_popup = if let (Some(pos), Some(tab)) = (click_pos, self.tabs.get(self.active_tab)) {
                    match tab {
                        WorkspaceTab::Query(q) => q.autocomplete.popup_rect
                            .map(|r| !r.contains(pos))
                            .unwrap_or(true),
                        _ => true,
                    }
                } else {
                    true
                };
                if outside_popup {
                    if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                        tab.autocomplete.dismiss();
                    }
                }
            }
        }

        // ArrowUp/ArrowDown: navigate autocomplete suggestions before TextEdit
        // moves the cursor to a different line.
        // Enter/Tab: commit autocomplete suggestion before TextEdit swallows the key.
        // 提示框未弹出时 Enter 只换行，由 TextEdit 处理。
        if autocomplete_visible {
            // Consume arrow keys so TextEdit doesn't also move the cursor
            let mut arrow_up = false;
            let mut arrow_down = false;
            ctx.input_mut(|input| {
                if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                    arrow_up = true;
                }
                if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                    arrow_down = true;
                }
            });
            if arrow_up || arrow_down {
                let tab_conn_id = match self.tabs.get(self.active_tab) {
                    Some(WorkspaceTab::Query(t)) => t.connection_id.clone(),
                    _ => None,
                };
                let db_kind = tab_conn_id.as_deref().map(|cid| self.database_kind_for_connection(cid));
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    let suggestion_count = build_query_autocomplete_suggestions(
                        tab,
                        &self.schema_cache,
                        db_kind,
                        &self.autocomplete_usage,
                        &self.loading_autocomplete_columns,
                    )
                    .len();
                    if arrow_up {
                        tab.autocomplete.selected_index =
                            tab.autocomplete.selected_index.saturating_sub(1);
                        tab.autocomplete.clicked_index = None;
                        tab.autocomplete.need_scroll_to_selected = true;
                    }
                    if arrow_down {
                        tab.autocomplete.selected_index = (tab.autocomplete.selected_index + 1)
                            .min(suggestion_count.saturating_sub(1));
                        tab.autocomplete.clicked_index = None;
                        tab.autocomplete.need_scroll_to_selected = true;
                    }
                }
            }

            // Don't consume Enter when table cell editing or batch save dialog is active
            // (Enter is handled by the cell editor / toolbar / dialog instead)
            let skip_enter_consume = self.pending_batch_save || matches!(
                self.tabs.get(self.active_tab),
                Some(WorkspaceTab::Table(tab)) if tab.editing_cell.is_some()
                    || !tab.pending_cell_changes.is_empty()
                    || tab.editing_cell.as_ref().map_or(false, |e| e.value != e.original_value || e.is_null != e.original_is_null)
                    || (tab.cell_selection_anchor.is_some() && tab.cell_selection_typing)
            );

            let mut enter_tab_pressed = false;
            ctx.input_mut(|input| {
                if !skip_enter_consume && input.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                    enter_tab_pressed = true;
                }
                if input.consume_key(egui::Modifiers::NONE, egui::Key::Tab) {
                    enter_tab_pressed = true;
                }
            });
            if enter_tab_pressed {
                let tab_conn_id = match self.tabs.get(self.active_tab) {
                    Some(WorkspaceTab::Query(t)) => t.connection_id.clone(),
                    _ => None,
                };
                let db_kind = tab_conn_id.as_deref().map(|cid| self.database_kind_for_connection(cid));
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    let cursor = tab.cursor_range.map(|r| r.primary.index).unwrap_or(tab.sql.chars().count());
                    let suggestions = build_query_autocomplete_suggestions(
                        tab,
                        &self.schema_cache,
                        db_kind,
                        &self.autocomplete_usage,
                        &self.loading_autocomplete_columns,
                    );
                    if let Some(s) = suggestions.get(tab.autocomplete.selected_index)
                        && !matches!(s.kind, SuggestionKind::Loading)
                    {
                        let text = s.insertion_text.as_deref().unwrap_or(&s.label);
                        let selected_label = s.label.clone();
                        let (new_sql, new_cursor) = apply_autocomplete_suggestion(
                            &tab.sql,
                            cursor,
                            tab.autocomplete.prefix_start_index,
                            text,
                            s.cursor_offset,
                        );
                        tab.sql = new_sql;
                        self.autocomplete_usage.record(&selected_label);
                        // +1 frame defer needed: TextEdit state not yet available
                        tab.autocomplete_cursor_target = Some(new_cursor);
                    }
                    tab.autocomplete.dismiss();
                    tab.editor_focus_requested = true;
                }
            }
        }

        let open_sidebar_selection = self.sidebar_has_focus
            && self.selected_tree_item.is_some()
            && self.tree_rename.is_none()
            && (self.sidebar_enter_pressed || ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::F2)
            }));
        if open_sidebar_selection {
            // 表/视图节点：Enter 触发重命名（macOS Finder 风格）
            if let Some(node) = self.selected_sidebar_node() {
                if matches!(node.node_type, ExplorerNodeType::Table | ExplorerNodeType::View) {
                    self.start_tree_rename(&node);
                } else {
                    let _ = self.open_selected_sidebar_item();
                }
            }
        }
        let refresh_active_workspace = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::R,
            )) || (input.modifiers.command && input.key_pressed(egui::Key::R))
        });
        if refresh_active_workspace {
            // 数据页刷新等同于「应用」当前筛选/排序条件，先计入历史
            let snapshot = {
                let tab = self.tabs.get(self.active_tab);
                match tab {
                    Some(WorkspaceTab::Table(tab)) => Some((
                        tab.table.clone(),
                        tab.preview_filter.clone(),
                        tab.preview_sort.clone(),
                    )),
                    _ => None,
                }
            };
            if let Some((table, filter, sort)) = snapshot {
                self.record_table_filter_history(
                    &table.connection_id,
                    &table.database,
                    &table.schema,
                    &table.table,
                    &filter,
                );
                self.record_table_sort_history(
                    &table.connection_id,
                    &table.database,
                    &table.schema,
                    &table.table,
                    &sort,
                );
            }
            self.refresh_active_workspace();
        }
        // Cmd+E: 最近打开的标签页
        let recent_tabs_shortcut = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::E,
            )) || (input.modifiers.command && !input.modifiers.shift && input.key_pressed(egui::Key::E))
        });
        if recent_tabs_shortcut {
            if !self.is_recent_tabs_open {
                self.record_recent_tab();
            }
            self.is_recent_tabs_open = !self.is_recent_tabs_open;
        }
        // Cmd+P: 历史筛选/排序（按当前展开的面板智能映射，toggle 开关）
        let history_shortcut = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::P,
            )) || (input.modifiers.command && !input.modifiers.shift && input.key_pressed(egui::Key::P))
        });
        if history_shortcut {
            // 非 Table tab（或没有活动 tab）时不响应
            if let Some(WorkspaceTab::Table(tab)) = self.tabs.get(self.active_tab) {
                // 按当前面板智能映射：排序面板展开→排序历史；否则默认筛选历史
                if tab.show_preview_sort && !tab.show_preview_filter {
                    self.is_sort_history_open = !self.is_sort_history_open;
                    self.is_filter_history_open = false;
                } else {
                    self.is_filter_history_open = !self.is_filter_history_open;
                    self.is_sort_history_open = false;
                }
            }
        }
        // Cmd+Shift+E: EXPLAIN current query
        let explain_current = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
                egui::Key::E,
            )) || (input.modifiers.command && input.modifiers.shift && input.key_pressed(egui::Key::E))
        });
        if explain_current {
            if let Some(WorkspaceTab::Query(tab)) = self.tabs.get(self.active_tab) {
                let selected = tab.cursor_range
                    .and_then(|r| if !r.is_empty() { Some(r.slice_str(&tab.sql).to_string()) } else { None });
                let mode = match selected {
                    Some(s) if !s.trim().is_empty() => ExecuteMode::Selection(Some(s)),
                    _ => ExecuteMode::Whole,
                };
                self.execute_explain_query(mode);
            }
        }
        // Cmd/Ctrl+Enter: 执行光标所在语句（有选区时执行选区）
        let query_editor_id = self.tabs.get(self.active_tab).and_then(|tab| match tab {
            WorkspaceTab::Query(tab) => {
                Some(egui::Id::from(format!("query-editor-{}", tab.id)))
            }
            _ => None,
        });
        let execute_statement_shortcut = query_editor_id
            .is_some_and(|editor_id| ctx.memory(|memory| memory.has_focus(editor_id)))
            && ctx.input_mut(|input| {
                input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)
            });
        if execute_statement_shortcut {
            // 先取出需要的字段，避免长期借用 tabs 后再查连接类型
            let context = match self.tabs.get(self.active_tab) {
                Some(WorkspaceTab::Query(tab)) => Some((
                    tab.connection_id.clone(),
                    tab.sql.clone(),
                    tab.cursor_range,
                    tab.cursor_range.and_then(|range| {
                        if range.is_empty() {
                            None
                        } else {
                            Some(range.slice_str(&tab.sql).to_string())
                        }
                    }),
                )),
                _ => None,
            };
            let mode = context.map(|(connection_id, sql, cursor, selected)| {
                if let Some(selected) = selected.filter(|text| !text.trim().is_empty()) {
                    return ExecuteMode::Selection(Some(selected));
                }
                // 语句边界按连接方言判断（PG 的 $$、--x 与 MySQL 的 # 语义不同）
                let kind = connection_id
                    .as_deref()
                    .map(|id| self.database_kind_for_connection(id))
                    .unwrap_or(DatabaseKind::MySql);
                match find_statement_at_cursor_for(&sql, cursor, kind) {
                    Some(statement) => ExecuteMode::Explicit(statement),
                    None => ExecuteMode::Whole,
                }
            });
            if let Some(mode) = mode {
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.autocomplete.dismiss();
                }
                self.execute_current_query(mode);
            }
        }
        // Cmd+S: save active query
        let save_query = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::S,
            )) || (input.modifiers.command && input.key_pressed(egui::Key::S))
        });
        if save_query {
            // 判断当前是否已选中保存查询
            let saved_state = self.tabs.get(self.active_tab).and_then(|tab| match tab {
                WorkspaceTab::Query(t) => {
                    let has_id = t.selected_saved_query_id.is_some();
                    let is_modified = {
                        let sql_changed = t
                            .selected_saved_query_sql
                            .as_deref()
                            .map(|orig| t.sql != orig)
                            .unwrap_or(false);
                        let conn_changed = t
                            .selected_saved_query_connection_id
                            .as_deref()
                            .map(|orig| t.connection_id.as_deref() != Some(orig))
                            .unwrap_or(false);
                        let db_changed = t.selected_saved_query_database != t.database;
                        sql_changed || conn_changed || db_changed
                    };
                    let cid = t
                        .connection_id
                        .clone()
                        .or_else(|| self.selected_connection.clone());
                    Some((has_id, is_modified, cid))
                }
                _ => None,
            });
            match saved_state {
                Some((true, true, Some(cid))) => {
                    // 已选中保存查询且内容已修改 → 直接更新
                    self.update_selected_saved_query(&cid);
                }
                Some((true, false, _)) => {
                    // 已选中保存查询但内容未修改 → 什么都不做
                }
                _ => {
                    // 未选中保存查询 → 弹出保存对话框
                    let connection_id = saved_state.and_then(|(_, _, cid)| cid);
                    if let Some(cid) = connection_id {
                        self.open_save_query_dialog(&cid);
                    } else {
                        self.status_level = StatusLevel::Error;
                        self.status_message = tr!("请先选择一个连接后再保存查询").into();
                    }
                }
            }
        }
        egui::TopBottomPanel::bottom("statusbar")
            .exact_height(24.0)
            .show(ctx, |ui| self.render_status_bar(ui));
        // 右侧文件面板：必须在 CentralPanel 之前声明
        self.render_files_panel_panel(ctx);
        egui::CentralPanel::default().show(ctx, |ui| self.render_tabs(ui));

        // 树节点拖拽幽灵名称渲染和释放检测
        if let Some(ref dragged_node) = self.node_drag_source.clone() {
            let pointer_pos = ctx.input(|i| i.pointer.hover_pos()).unwrap_or_default();
            let node_name = &dragged_node.name;
            let palette = MacUiPalette::from(&self.theme);

            // 幽灵名称跟随鼠标
            egui::Area::new("node-drag-ghost".into())
                .order(egui::Order::Foreground)
                .fixed_pos(pointer_pos + egui::vec2(12.0, -12.0))
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(palette.selection_bg.gamma_multiply(0.5))
                        .stroke(Stroke::new(1.0, palette.selection_stroke))
                        .corner_radius(self.theme.colors.radius_lg)
                        .inner_margin(egui::Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(node_name)
                                        .size(self.theme.fonts.md)
                                        .color(palette.text),
                                );
                            });
                        });
                });

            // 按 Escape 取消拖拽
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.node_drag_source = None;
            }

            // 释放检测：插入到当前查询编辑器
            let released = ctx.input(|i| i.pointer.any_released());
            if released {
                let insert_name = node_name.clone();
                let node_type = dragged_node.node_type.clone();
                let kind = self.database_kind_for_connection(&dragged_node.connection_id);
                let insert_text = match node_type {
                    ExplorerNodeType::Table | ExplorerNodeType::View => {
                        if kind == DatabaseKind::MongoDb {
                            format!("db.{}", insert_name)
                        } else {
                            match (&dragged_node.schema, &dragged_node.database) {
                                (Some(s), _) => format!("{s}.{insert_name}"),
                                (None, Some(_)) => insert_name.clone(),
                                _ => insert_name.clone(),
                            }
                        }
                    }
                    _ => insert_name.clone(),
                };
                // 查找当前活动的查询编辑器并插入文本
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    let char_idx = tab.cursor_range
                        .map(|r| r.primary.index)
                        .unwrap_or(tab.sql.chars().count());
                    // char_idx 是字符索引，需要转成字节索引
                    let byte_idx = tab.sql.char_indices()
                        .nth(char_idx)
                        .map(|(pos, _)| pos)
                        .unwrap_or(tab.sql.len());

                    // 前后空格补齐（仅依据光标相邻字符）
                    let left = tab.sql[..byte_idx].chars().next_back();
                    let right = tab.sql[byte_idx..].chars().next();
                    let pad_left = left.is_some_and(needs_space_padding);
                    let pad_right = right.is_some_and(needs_space_padding);
                    let padded = format!(
                        "{}{}{}",
                        if pad_left { " " } else { "" },
                        insert_text,
                        if pad_right { " " } else { "" },
                    );

                    tab.sql.insert_str(byte_idx, &padded);
                    // 光标放在插入内容之后（不含后置空格），需计入前置补的空格
                    let new_char_idx = char_idx
                        + usize::from(pad_left)
                        + insert_text.chars().count();
                    tab.cursor_range = Some(egui::text::CCursorRange::one(
                        egui::text::CCursor::new(new_char_idx),
                    ));
                    // 拖拽插入内容时不触发智能提示
                    tab.autocomplete.dismiss();
                    // 请求焦点并设置光标到插入内容之后
                    tab.editor_focus_requested = true;
                    tab.autocomplete_cursor_target = Some(new_char_idx);
                }
                self.node_drag_source = None;
                ctx.request_repaint();
            }
        }
        // 连接拖拽幽灵名称渲染
        if let Some(ref drag_id) = self.sidebar_drag_source.clone() {
            let pointer_pos = ctx.input(|i| i.pointer.hover_pos()).unwrap_or_default();
            let palette = MacUiPalette::from(&self.theme);
            // 从连接列表中获取连接名称
            let conn_name = self.connections.iter()
                .find(|c| &c.id == drag_id)
                .map(|c| c.name.clone())
                .unwrap_or_default();
            if !conn_name.is_empty() {
                egui::Area::new("sidebar-drag-ghost".into())
                    .order(egui::Order::Foreground)
                    .fixed_pos(pointer_pos + egui::vec2(12.0, -12.0))
                    .interactable(false)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(palette.selection_bg.gamma_multiply(0.5))
                            .stroke(Stroke::new(1.0, palette.selection_stroke))
                            .corner_radius(self.theme.colors.radius_lg)
                            .inner_margin(egui::Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&conn_name)
                                            .size(self.theme.fonts.md)
                                            .color(palette.text),
                                    );
                                });
                            });
                    });
                // Escape 取消拖拽
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.sidebar_drag_source = None;
                }
                ctx.request_repaint();
            }
        }
        // 已保存查询拖拽幽灵名称渲染
        let saved_query_ghost = if let Some(WorkspaceTab::Query(tab)) = self.tabs.get(self.active_tab) {
            match &tab.saved_query_drag_source {
                Some(SavedQueryDragSource::Query(_, title)) => Some((title.clone(), false)),
                Some(SavedQueryDragSource::Conn(id)) => {
                    let name = self.connections.iter().find(|c| &c.id == id).map(|c| c.name.clone())
                        .unwrap_or_else(|| id.clone());
                    Some((name, true))
                }
                Some(SavedQueryDragSource::Db(_, db)) => Some((db.clone(), true)),
                None => None,
            }
        } else {
            None
        };
        if let Some((ghost_text, is_node)) = saved_query_ghost {
            let pointer_pos = ctx.input(|i| i.pointer.hover_pos()).unwrap_or_default();
            let palette = MacUiPalette::from(&self.theme);
            egui::Area::new("saved-query-drag-ghost".into())
                .order(egui::Order::Foreground)
                .fixed_pos(pointer_pos + egui::vec2(12.0, -12.0))
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(palette.selection_bg.gamma_multiply(0.5))
                        .stroke(Stroke::new(1.0, palette.selection_stroke))
                        .corner_radius(self.theme.colors.radius_lg)
                        .inner_margin(egui::Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(ghost_text)
                                        .size(self.theme.fonts.md)
                                        .color(palette.text),
                                );
                                if is_node {
                                    ui.label(
                                        RichText::new(tr!("（节点）"))
                                            .size(self.theme.fonts.xs)
                                            .color(palette.weak_text),
                                    );
                                }
                            });
                        });
                });
            // Escape 取消拖拽
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                    tab.saved_query_drag_source = None;
                    tab.saved_query_drag_target = None;
                }
            }
            ctx.request_repaint();
        }
        // 处理 AI 连接测试结果
        if let Some(rx) = self.pending_ai_test.take() {
            if let Ok(result) = rx.try_recv() {
                match result {
                    Ok(_) => self.ai_settings_form.test_status = Some(tr!("连接成功").to_string()),
                    Err(e) => self.ai_settings_form.test_status = Some(tr!("连接失败: {}", e).to_string()),
                }
            } else {
                self.pending_ai_test = Some(rx);
            }
        }
        // 文件标签页：绑定同步 + 自动保存（编辑发生在 CentralPanel 渲染期间，故放在其后）
        self.sync_file_binding_for_active_tab();
        self.auto_save_file_tabs(ctx);
        self.render_connection_dialog(ctx);
        self.render_delete_confirm_dialog(ctx);
        self.render_saved_query_dialog(ctx);
        self.render_ddl_input_dialog(ctx);
        self.render_config_passphrase_dialog(ctx);
        self.render_ddl_delete_dialog(ctx);
        self.render_delete_connection_dialog(ctx);
        self.render_batch_save_confirm_dialog(ctx);
        self.render_query_batch_save_confirm_dialog(ctx);
        self.render_shortcuts_dialog(ctx);
        self.render_log_window(ctx);
        self.render_scroll_speed_dialog(ctx);
        self.render_recent_tabs_dialog(ctx);
        self.render_filter_history_dialog(ctx);
        self.render_sort_history_dialog(ctx);
        self.render_sql_dump_progress(ctx);
        self.render_ai_settings_dialog(ctx);
        self.render_file_conflict_dialog(ctx);
        self.render_files_entry_dialog(ctx);
        self.render_files_delete_confirm(ctx);

        // Cmd+Shift+D: 在侧栏选中对象上新建查询。
        // 必须先于 Cmd+D 消费：egui 的快捷键匹配会忽略多余的 Shift，
        // 否则 Cmd+Shift+D 会先命中 Cmd+D。
        let new_query_on_node = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
                egui::Key::D,
            ))
        });
        if new_query_on_node {
            self.new_query_on_selected_node();
        }

        // Cmd+D: new query tab（优先沿用激活标签页的连接/库）
        let new_query = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::D,
            )) || (input.modifiers.command
                && !input.modifiers.shift
                && input.key_pressed(egui::Key::D))
        });
        if new_query {
            self.new_query_from_context();
        }

        // Keyboard shortcut: close current tab with Cmd+W or Cmd+Shift+W
        let close_tab = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::W,
            )) || (input.modifiers.command && !input.modifiers.shift && input.key_pressed(egui::Key::W))
                || input.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
                    egui::Key::W,
                )) || (input.modifiers.command && input.modifiers.shift && input.key_pressed(egui::Key::W))
        });
        if close_tab {
            self.close_workspace_tab(self.active_tab);
        }

        // Keyboard shortcut: Cmd+2 切换 DDL 面板（表信息页）
        let toggle_ddl_panel = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Num2,
            )) || (input.modifiers.command && input.key_pressed(egui::Key::Num2))
        });
        if toggle_ddl_panel {
            if let Some(WorkspaceTab::TableSummary(tab)) = self.tabs.get_mut(self.active_tab) {
                tab.ddl_panel_visible = !tab.ddl_panel_visible;
                self.ddl_panel_default_expanded = tab.ddl_panel_visible;
                let _ = self.services.save_ui_state(
                    "ddl_panel_expanded",
                    if tab.ddl_panel_visible { "1" } else { "0" },
                );
                // 展开时若有选中行但尚无目标，自动加载选中行的 DDL
                if tab.ddl_panel_visible && tab.ddl_target.is_none() {
                    if let Some(&ri) = tab.selected_indices.iter().next() {
                        if let Some(s) = Self::summary_display_items(tab).get(ri) {
                            let node = summary_to_node(s, tab);
                            tab.pending_actions.push(SummaryContextAction::ShowDdl { node });
                        }
                    }
                }
            }
        }

        // Keyboard shortcut: Cmd+1 切换侧边栏折叠
        let toggle_sidebar = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Num1,
            )) || (input.modifiers.command && input.key_pressed(egui::Key::Num1))
        });
        if toggle_sidebar {
            self.sidebar_collapsed = !self.sidebar_collapsed;
            let _ = self.services.save_ui_state(
                "sidebar_collapsed",
                if self.sidebar_collapsed { "1" } else { "0" },
            );
        }

        // Keyboard shortcut: Cmd+[ / Cmd+] tab history navigation
        let tab_back = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::OpenBracket,
            )) || (input.modifiers.command && input.key_pressed(egui::Key::OpenBracket))
        });
        if tab_back {
            self.tab_back();
        }
        let tab_forward = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::CloseBracket,
            )) || (input.modifiers.command && input.key_pressed(egui::Key::CloseBracket))
        });
        if tab_forward {
            self.tab_forward();
        }

        // Keyboard shortcut: Cmd+/ toggle line comment
        let toggle_comment = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Slash,
            )) || (input.modifiers.command && input.key_pressed(egui::Key::Slash))
        });
        if toggle_comment {
            let connection_id = match self.tabs.get(self.active_tab) {
                Some(WorkspaceTab::Query(tab)) => tab.connection_id.clone(),
                _ => None,
            };
            let is_mongo = connection_id
                .as_deref()
                .map(|cid| self.database_kind_for_connection(cid) == DatabaseKind::MongoDb)
                .unwrap_or(false);
            let comment_prefix = if is_mongo { "// " } else { "-- " };
            if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(self.active_tab) {
                toggle_sql_line_comment(&mut tab.sql, &mut tab.cursor_range, comment_prefix);
            }
        }

        // Keyboard shortcut: Cmd+= / Cmd+- zoom in/out, Cmd+0 reset zoom
        let original_zoom = self.zoom_factor;
        let zoom_in = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Equals,
            )) || input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Plus,
            )) || (input.modifiers.command && input.key_pressed(egui::Key::Equals))
                || (input.modifiers.command && input.key_pressed(egui::Key::Plus))
        });
        let zoom_out = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Minus,
            )) || (input.modifiers.command && input.key_pressed(egui::Key::Minus))
        });
        let zoom_reset = ctx.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Num0,
            )) || (input.modifiers.command && input.key_pressed(egui::Key::Num0))
        });
        if zoom_in {
            self.zoom_factor = (self.zoom_factor * 1.1).min(3.0);
        }
        if zoom_out {
            self.zoom_factor = (self.zoom_factor / 1.1).max(0.5);
        }
        if zoom_reset {
            self.zoom_factor = 1.0;
        }
        if (self.zoom_factor - original_zoom).abs() > 0.001 {
            let zoom_pct = (self.zoom_factor * 100.0).round() as i32;
            self.status_message = tr!("缩放: {}%", zoom_pct);
        }

        render_copied_tooltip_if_active(ctx, &self.theme.colors, &self.theme.fonts);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self
            .services
            .save_ui_state("sidebar_width", &format!("{:.1}", self.sidebar_width));
        let _ = self
            .services
            .save_ui_state("theme_v2", if self.use_dark_theme { "dark" } else { "light" });
        let _ = self
            .services
            .save_ui_state("zoom_factor", &format!("{:.2}", self.zoom_factor));
        let _ = self
            .services
            .save_ui_state("scroll_speed", &format!("{:.1}", self.scroll_speed));
        save_versioned_json(&self.services, "recent_tabs", &self.recent_tabs);
    }
}

impl QueryTabState {
    /// 请求中断当前在途语句；标志位保留到执行任务回传收尾消息后由 UI 清空
    fn request_cancel(&mut self) {
        if let Some(flag) = &self.cancel_flag {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn new(connection_id: Option<String>) -> Self {
        Self {
            id: format!("query-{}", uuid::Uuid::new_v4()),
            title: tr!("查询").into(),
            connection_id,
            database: None,
            database_kind: DatabaseKind::MySql,
            fold_candidates_kind: DatabaseKind::MySql,
            sql: String::new(),
            file_path: None,
            file_saved_text: None,
            file_disk_mtime: None,
            file_dirty_since: None,
            cursor_range: None,
            column_block: None,
            extra_cursors: Vec::new(),
            option_drag_start: None,
            result: None,
            history: Vec::new(),
            saved_queries: Vec::new(),
            all_saved_queries: Vec::new(),
            messages: Vec::new(),
            error: None,
            active_bottom_tab: QueryBottomTab::Messages,
            last_executed_sql: None,
            last_execute_batch: None,
            result_sort: TableSortState::default(),
            result_selections: Vec::new(),
            column_order: Vec::new(),
            column_drag: None,
            result_column_widths: None,
            result_column_resize_drag: None,
            result_row_number_width: 42.0,
            result_row_num_resize_drag: None,
            multi_results: Vec::new(),
            multi_statements: Vec::new(),
            executed_statements: Vec::new(),            selected_result_index: 0,
            editor_focus_requested: true,
            editor_height: None,
            bottom_panel_collapsed: true,
            bottom_panel_closed: false,
            run_result_count: 0,
            result_serials: Vec::new(),
            next_result_serial: 1,
            saved_queries_panel_visible: true,
            saved_queries_panel_width: None,
            saved_query_tree_collapsed: HashSet::new(),
            saved_query_tree_order: HashMap::new(),
            saved_query_drag_source: None,
            saved_query_drag_target: None,
            folded: Vec::new(),
            fold_candidates: Vec::new(),
            fold_candidates_sql_snapshot: String::new(),
            fold_display: None,
            fold_display_sql_snapshot: String::new(),
            selected_saved_query_id: None,
            saved_query_layout_snapshot: None,
            saved_query_locate_target: None,
            selected_saved_query_sql: None,
            selected_saved_query_connection_id: None,
            selected_saved_query_database: None,
            autocomplete: AutocompleteState::default(),
            autocomplete_cursor_target: None,
            limit_result_rows: true,
            query_only: true,
            row_limit_applied: false,
            last_execute_mode: None,
            force_unlimited_once: false,
            cancel_flag: None,
            explain_tree: None,
            is_explain: false,
            explain_view_mode: ExplainViewMode::Tree,
            query_explain_json: None,
            search: TableSearchState::default(),
            find: EditorFindState::default(),
            edit_context: None,
            pending_edit_context_analysis: false,
            edit_context_pending: false,
            manual_edit_prompt: false,
            ai_stream_rx: None,
            ai_task: None,
            ai_conversation: Vec::new(),
            ai_streaming_text: String::new(),
            ai_is_streaming: false,
            history_loading: false,
            ai_done_rx: None,
            ai_input: String::new(),
            ai_text_select_rows: BTreeSet::new(),
            md_cache: CommonMarkCache::default(),
        }
    }

    fn current_selections(&self) -> &QueryResultSelectionState {
        self.result_selections.get(self.selected_result_index).unwrap_or(&EMPTY_SELECTIONS)
    }

    /// 重新计算折叠候选；根据现有 folded 保留仍有效的折叠。
    fn refresh_folds(&mut self) {
        // 该函数每帧都会被调用；大 SQL 的括号扫描是 O(n²) 级，必须按内容缓存，
        // 否则粘贴/打开大脚本后界面会明显卡死。
        if self.fold_candidates_sql_snapshot == self.sql
            && self.fold_candidates_kind == self.database_kind
        {
            return;
        }
        self.fold_candidates_sql_snapshot = self.sql.clone();
        self.fold_candidates_kind = self.database_kind;
        self.fold_candidates =
            crate::fold::find_fold_candidates_for(&self.sql, Some(self.database_kind));
        self.folded.retain(|f| {
            self.fold_candidates.iter().any(|c| {
                c.open_line == f.open_line && crate::fold::fold_content_hash(&self.sql, c) == f.content_hash
            })
        });
    }

    fn current_selections_mut(&mut self) -> &mut QueryResultSelectionState {
        while self.result_selections.len() <= self.selected_result_index {
            self.result_selections.push(QueryResultSelectionState::default());
        }
        &mut self.result_selections[self.selected_result_index]
    }

    /// 展开并重新打开底部结果面板（执行、切到消息/历史/AI 时调用）
    fn open_bottom_panel(&mut self) {
        self.bottom_panel_collapsed = false;
        self.bottom_panel_closed = false;
    }
}

static EMPTY_SELECTIONS: QueryResultSelectionState = QueryResultSelectionState {
    selected_columns: BTreeSet::new(),
    column_selection_anchor: None,
    selected_result_rows: BTreeSet::new(),
    selected_result_row: None,
    selection_anchor_row: None,
    cell_selection_anchor: None,
    cell_selection_current: None,
    cell_selection_typing: false,
    cell_selection_input: String::new(),
    cell_selection_focus_requested: false,
    cell_selection_is_null: false,
    cell_selection_auto_scroll_y: 0.0,
    cell_selection_drag_started: false,
};

// #region debug-point shared:reporter


// #endregion

impl ConnectionFormState {
    fn from_profile(profile: &ConnectionProfile) -> Self {
        Self {
            name: profile.name.clone(),
            kind: profile.kind,
            group_name: profile.group_name.clone().unwrap_or_default(),
            host: profile.host.clone(),
            port: profile.port.to_string(),
            username: profile.username.clone(),
            password: String::new(),
            default_database: profile.default_database.clone().unwrap_or_default(),
            save_password: profile.password_saved,
            ssl_mode: profile.ssl_mode,
            direct_connection: profile.direct_connection,
            replica_set: profile.replica_set.clone().unwrap_or_default(),
            connection_uri: profile.connection_uri.clone().unwrap_or_default(),
            file_path: profile.file_path.clone().unwrap_or_default(),
            ssl_ca_cert: profile.ssl_ca_cert.clone().unwrap_or_default(),
            ssl_client_cert: profile.ssl_client_cert.clone().unwrap_or_default(),
            ssl_client_key: profile.ssl_client_key.clone().unwrap_or_default(),
            ssl_client_key_password: profile.ssl_client_key_password.clone().unwrap_or_default(),
            mongo_auth_source: profile.mongo_auth_source.clone().unwrap_or_default(),
            mongo_read_preference: profile
                .mongo_read_preference
                .clone()
                .unwrap_or_default(),
            ssh_tunnel_enabled: profile.ssh_tunnel.as_ref().is_some_and(|ssh| ssh.enabled),
            ssh_host: profile
                .ssh_tunnel
                .as_ref()
                .map(|ssh| ssh.host.clone())
                .unwrap_or_else(|| "127.0.0.1".into()),
            ssh_port: profile
                .ssh_tunnel
                .as_ref()
                .map(|ssh| ssh.port.to_string())
                .unwrap_or_else(|| "22".into()),
            ssh_username: profile
                .ssh_tunnel
                .as_ref()
                .map(|ssh| ssh.username.clone())
                .unwrap_or_default(),
            ssh_auth_method: profile
                .ssh_tunnel
                .as_ref()
                .map(|ssh| ssh.auth_method)
                .unwrap_or(SshAuthMethod::Password),
            ssh_password: profile.ssh_password.clone().unwrap_or_default(),
            ssh_private_key_path: profile
                .ssh_tunnel
                .as_ref()
                .map(|ssh| ssh.private_key_path.clone())
                .unwrap_or_default(),
            ssh_passphrase: profile.ssh_passphrase.clone().unwrap_or_default(),
            proxy_enabled: profile.proxy.as_ref().is_some_and(|proxy| proxy.enabled),
            proxy_type: profile
                .proxy
                .as_ref()
                .map(|proxy| proxy.proxy_type)
                .unwrap_or(ProxyType::Socks5),
            proxy_host: profile
                .proxy
                .as_ref()
                .map(|proxy| proxy.host.clone())
                .unwrap_or_else(|| "127.0.0.1".into()),
            proxy_port: profile
                .proxy
                .as_ref()
                .map(|proxy| proxy.port.to_string())
                .unwrap_or_else(|| "1080".into()),
            proxy_username: profile
                .proxy
                .as_ref()
                .map(|proxy| proxy.username.clone())
                .unwrap_or_default(),
            proxy_password: profile.proxy_password.clone().unwrap_or_default(),
            advanced_tab: false,
            advanced_section: 0,
        }
    }

    fn to_input(&self) -> ConnectionProfileInput {
        let has_password = !self.password.trim().is_empty();
        ConnectionProfileInput {
            name: self.name.clone(),
            kind: self.kind,
            group_name: optional_string(&self.group_name),
            host: self.host.clone(),
            port: self.port.trim().parse::<u16>().unwrap_or(0),
            username: self.username.clone(),
            password: optional_string(&self.password),
            default_database: optional_string(&self.default_database),
            save_password: self.save_password || has_password,
            ssl_mode: self.ssl_mode,
            direct_connection: self.direct_connection,
            replica_set: optional_string(&self.replica_set),
            connection_uri: optional_string(&self.connection_uri),
            file_path: optional_string(&self.file_path),
            ssh_tunnel: self.ssh_tunnel_enabled.then(|| SshTunnelConfig {
                enabled: true,
                host: self.ssh_host.trim().to_string(),
                port: self.ssh_port.trim().parse::<u16>().unwrap_or(22),
                username: self.ssh_username.trim().to_string(),
                auth_method: self.ssh_auth_method,
                private_key_path: self.ssh_private_key_path.trim().to_string(),
            }),
            proxy: self.proxy_enabled.then(|| ProxyConfig {
                enabled: true,
                proxy_type: self.proxy_type,
                host: self.proxy_host.trim().to_string(),
                port: self.proxy_port.trim().parse::<u16>().unwrap_or(1080),
                username: self.proxy_username.trim().to_string(),
            }),
            ssl_ca_cert: optional_string(&self.ssl_ca_cert),
            ssl_client_cert: optional_string(&self.ssl_client_cert),
            ssl_client_key: optional_string(&self.ssl_client_key),
            mongo_auth_source: optional_string(&self.mongo_auth_source),
            mongo_read_preference: optional_string(&self.mongo_read_preference),
            ssh_password: secret_string(&self.ssh_password),
            ssh_passphrase: secret_string(&self.ssh_passphrase),
            proxy_password: secret_string(&self.proxy_password),
            ssl_client_key_password: secret_string(&self.ssl_client_key_password),
        }
    }
}

enum SidebarAction {
    OpenConnection(String),
    ToggleNode(String, ExplorerNode),
    OpenTable { node: ExplorerNode, load_data: bool, force_new_tab: bool },
    /// Shift+单击表/视图：打开表信息页并展示 DDL
    OpenTableDdl { node: ExplorerNode },
    OpenRoutine { node: ExplorerNode, force_new_tab: bool },
    RefreshConnection(String),
    /// 清空该连接的元数据缓存并重新加载（外部 DDL 后手动刷新）
    ClearMetadataCache(String),
    RefreshNode(String, ExplorerNode),
    DdlInput(DdlInputDialog),
    DdlDelete(DdlPendingDelete),
    CreateTable {
        connection_id: String,
        database: String,
        schema: Option<String>,
    },
    CommitTreeRename,
    CancelTreeRename,
    StartTreeRename(ExplorerNode),
    OpenTableSummary {
        connection_id: String,
        database: String,
        schema: Option<String>,
        db_label: String,
        ddl_target: Option<ExplorerNode>,
    },
}

enum TabUiAction {
    None,
    ExecuteQuery(ExecuteMode),
    /// 结果区「显示全部」：跳过默认 LIMIT 1000，按上次模式重跑
    ExecuteQueryUnlimited,
    /// 结果区刷新：重新执行当前结果页对应的语句
    RefreshQueryResult,
    ExplainQuery(ExecuteMode),
    StopExecution,
    RefreshQueryHistory,
    OpenSaveQueryDialog(String),
    UpdateSelectedSavedQuery(String),
    ShowStatusError(String),
    OpenRenameSavedQueryDialog(SavedQueryEntry),
    PromptDeleteSavedQuery(SavedQueryEntry),
    RefreshActiveTable { reload_definition: bool },
    RecordFilterHistory {
        connection_id: String,
        database: Option<String>,
        schema: Option<String>,
        table: String,
        state: TableFilterState,
    },
    RecordSortHistory {
        connection_id: String,
        database: Option<String>,
        schema: Option<String>,
        table: String,
        state: TableSortState,
    },
    ToggleFilterHistory,
    ToggleSortHistory,
    ExportActiveResult(ExportFormat),
    CopyTextToClipboard {
        text: String,
        status_message: String,
    },
    SavePendingCellChanges,
    CancelPendingCellChanges,
    SaveQueryTabCellChanges,
    CancelQueryTabCellChanges,
    EnableManualQueryEdit(String),
    SavePendingInsertRow,
    DeleteActiveTableRows(Vec<usize>),
    CopyActiveTableRowsAsInsert(Vec<usize>),
    CopyActiveTableRowsAsInsertWithoutPk(Vec<usize>),
    CopyActiveTableRowsAsUpdate(Vec<usize>),
    CopyActiveTableRowsAsTsv(Vec<usize>, bool),
    CopyActiveTableRowsAsJson(Vec<usize>),
    CopyQueryRowsAsTsv(Vec<usize>, Vec<String>, bool),
    CopyQueryRowsAsJson(Vec<usize>, Vec<String>),
    CopyColumnData(Vec<String>),
    CopyColumnAsInCondition(Vec<String>, Option<String>),
    ConnectionChanged {
        connection_id: Option<String>,
    },
    NewQueryFromTable {
        connection_id: String,
        database: Option<String>,
        schema: Option<String>,
        table: String,
    },
    /// Shift+单击表名：打开表信息页并展示 DDL
    OpenTableDdl {
        connection_id: String,
        database: Option<String>,
        schema: Option<String>,
        table: String,
        is_view: bool,
    },
    /// Cmd/Ctrl+单击表名：打开表数据页
    OpenTableData {
        connection_id: String,
        database: Option<String>,
        schema: Option<String>,
        table: String,
        is_view: bool,
    },
    /// 在新建查询页打开一段 SQL（例如表/存储过程的 DDL）
    OpenSqlInNewQuery {
        connection_id: String,
        database: Option<String>,
        sql: String,
    },
    LocateInSidebar {
        connection_id: String,
        db_kind: DatabaseKind,
        database: Option<String>,
        schema: Option<String>,
        table_name: Option<String>,
    },
    ExecuteStructureSql(String),
    LoadSavedQuery(String),
    CreateTableExecute,
    GenerateData,
    ReorderSavedQueries(Vec<(String, i32)>),
    MoveSavedQuery { id: String, target_connection_id: String, target_database: Option<String> },
    SaveSavedQueryTreeState(Vec<String>),
    SaveTreeOrder(Vec<(String, i32)>),
    LoadFile(std::path::PathBuf),
    AiOptimizeStatement(String),
    AiExplainStatement(String),
    AiDataQuality,
    AiDataAnalysis,
    SwitchAiModel(usize),
    OpenAiSettings,
    OpenAiChat,
    SetDdlPanelExpanded(bool),
}

#[derive(Clone)]
enum ExecuteMode {
    Whole,
    Selection(Option<String>),
    Explicit(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueryBottomTab {
    Results,
    Messages,
    History,
    ExplainPlan,
    AiChat,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TableViewMode {
    Data,
    Structure,
    Indexes,
    Definition,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportFormat {
    Csv,
    Xlsx,
    Sql,
}

/// 按钮独立样式，每个按钮调用时传入自己的样式
#[derive(Clone, Copy)]
struct ButtonStyle {
    fill: Color32,
    text: Color32,
    stroke: Stroke,
    font_size: f32,
    min_width: f32,
    min_height: f32,
    corner_radius: f32,
}

// 常用按钮样式










// 迷你按钮样式







#[derive(Clone, Copy)]
enum StatusLevel {
    Normal,
    Pending,
    Success,
    Error,
}

#[derive(Clone, Copy)]
struct MacUiPalette {
    toolbar_bg: Color32,
    sidebar_bg: Color32,
    workspace_bg: Color32,
    card_bg: Color32,
    table_header_bg: Color32,
    table_alt_bg: Color32,
    search_bg: Color32,
    border: Color32,
    soft_border: Color32,
    table_grid: Color32,
    selection_bg: Color32,
    selection_stroke: Color32,
    selection_text: Color32,
    expand_arrow: Color32,
    text: Color32,
    weak_text: Color32,
    muted_dot: Color32,
    success: Color32,
    danger: Color32,
    warning: Color32,
    tab_idle_bg: Color32,
    primary_button_bg: Color32,
    primary_button_stroke: Color32,
    primary_button_text: Color32,
    secondary_button_bg: Color32,
    secondary_button_stroke: Color32,
    secondary_button_text: Color32,
    accent_button_bg: Color32,
    accent_button_stroke: Color32,
    accent_button_text: Color32,
    modified_button_bg: Color32,
    modified_button_stroke: Color32,
    modified_button_text: Color32,
    subtle_button_bg: Color32,
    subtle_button_stroke: Color32,
    subtle_button_text: Color32,
    index_badge: Color32,
    null_preview: Color32,
    sidebar_search_match_fg: Color32,
    fonts: ui_theme::FontSizes,
    radius_sm: f32,
    radius_md: f32,
    radius_lg: f32,
    radius_xl: f32,
    radius_xxl: f32,
}

impl From<&ui_theme::Theme> for MacUiPalette {
    fn from(t: &ui_theme::Theme) -> Self {
        let c = &t.colors;
        Self {
            toolbar_bg: c.toolbar_bg,
            sidebar_bg: c.sidebar_bg,
            workspace_bg: c.workspace_bg,
            card_bg: c.card_bg,
            table_header_bg: c.table_header_bg,
            table_alt_bg: c.table_alt_bg,
            search_bg: c.search_bg,
            border: c.border,
            soft_border: c.soft_border,
            table_grid: c.table_grid,
            selection_bg: c.selection_bg,
            selection_stroke: c.selection_stroke,
            selection_text: c.selection_text,
            expand_arrow: c.expand_arrow,
            text: c.text,
            weak_text: c.weak_text,
            muted_dot: c.muted_dot,
            success: c.success,
            danger: c.danger,
            warning: c.warning,
            tab_idle_bg: c.tab_idle_bg,
            primary_button_bg: c.primary_button_bg,
            primary_button_stroke: c.primary_button_stroke,
            primary_button_text: c.primary_button_text,
            secondary_button_bg: c.secondary_button_bg,
            secondary_button_stroke: c.secondary_button_stroke,
            secondary_button_text: c.secondary_button_text,
            accent_button_bg: c.accent_button_bg,
            accent_button_stroke: c.accent_button_stroke,
            accent_button_text: c.accent_button_text,
            modified_button_bg: c.modified_button_bg,
            modified_button_stroke: c.modified_button_stroke,
            modified_button_text: c.modified_button_text,
            subtle_button_bg: c.subtle_button_bg,
            subtle_button_stroke: c.subtle_button_stroke,
            subtle_button_text: c.subtle_button_text,
            index_badge: c.index_badge,
            null_preview: c.null_preview,
            sidebar_search_match_fg: c.sidebar_search_match_fg,
            fonts: t.fonts.clone(),
            radius_sm: c.radius_sm,
            radius_md: c.radius_md,
            radius_lg: c.radius_lg,
            radius_xl: c.radius_xl,
            radius_xxl: c.radius_xxl,
        }
    }
}

impl QueryBottomTab {
    fn label(self) -> &'static str {
        match self {
            Self::Results => tr!("结果"),
            Self::Messages => tr!("消息"),
            Self::History => tr!("历史"),
            Self::ExplainPlan => tr!("执行计划"),
            Self::AiChat => tr!("AI 助手"),
        }
    }
}

impl TableViewMode {
    fn label(self) -> &'static str {
        match self {
            Self::Data => tr!("数据"),
            Self::Structure => tr!("结构"),
            Self::Indexes => tr!("索引"),
            Self::Definition => "DDL",
        }
    }
}

// ── EXPLAIN 辅助函数 ──


















fn parse_mysql_explain_line(content: &str) -> (String, String, Option<String>, Option<String>, Option<String>) {
    // Example: "Sort: city.population  (actual time=0.053..0.054 rows=2 loops=1)"
    // Example: "Table scan on city  (actual time=0.023..0.028 rows=6 loops=1)"
    let (main, stats_part): (&str, &str) = if let Some(idx) = content.rfind("(actual") {
        (content[..idx].trim(), &content[idx..])
    } else if let Some(idx) = content.rfind("(cost=") {
        (content[..idx].trim(), &content[idx..])
    } else {
        (content.trim(), "")
    };

    let (operation, detail) = if let Some(colon_pos) = main.find(':') {
        (main[..colon_pos].trim().to_string(), main[colon_pos + 1..].trim().to_string())
    } else {
        (main.to_string(), String::new())
    };

    let actual_time = extract_stat(stats_part, "time=");
    let actual_rows = extract_stat(stats_part, "rows=");
    let actual_loops = extract_stat(stats_part, "loops=");

    (operation, detail, actual_time, actual_rows, actual_loops)
}







struct ResultTableActionResult {
    sort_click: Option<(String, bool)>,
    action: TabUiAction,
}

/// 只读结果单元格的内联编辑器状态（单击打开，可选中复制，修改不保存）
#[derive(Clone)]
struct QueryCellReadOnlyEditState {
    column: String,
    row_index: usize,
    /// 结果页序列号：切换/重新执行后旧编辑器不能继续显示
    result_serial: u64,
    input: String,
    focus_requested: bool,
}











































































enum ParsedDdlItem {
    Column {
        name: String,
        data_type: String,
        modifiers: String,
    },
    Constraint(String),
}

































/// 按搜索关键字（大小写不敏感）拆分文本，返回 (匹配前, 匹配段, 匹配后, 匹配字节范围)
fn split_by_keyword<'a>(text: &'a str, keyword: &str) -> Option<(&'a str, &'a str, &'a str, (usize, usize))> {
    if keyword.is_empty() {
        return None;
    }
    let lower_text = text.to_lowercase();
    let lower_kw = keyword.to_lowercase();
    let match_start = lower_text.find(&lower_kw)?;
    let match_end = match_start + lower_kw.len();
    Some((
        &text[..match_start],
        &text[match_start..match_end],
        &text[match_end..],
        (match_start, match_end),
    ))
}









/// 相对时间描述（如「3 分钟前」）
fn format_relative_time(recorded_at: chrono::DateTime<chrono::Utc>) -> String {
    let seconds = (chrono::Utc::now() - recorded_at).num_seconds().max(0);
    if seconds < 60 {
        tr!("刚刚").to_string()
    } else if seconds < 3600 {
        tr!("{} 分钟前", seconds / 60)
    } else if seconds < 86400 {
        tr!("{} 小时前", seconds / 3600)
    } else {
        tr!("{} 天前", seconds / 86400)
    }
}






/// 当前结果页对应的原始语句（刷新重跑时使用，不依赖编辑器当前内容）。
pub(in crate::app) fn result_page_statement(tab: &QueryTabState) -> Option<String> {
    tab.multi_statements
        .get(tab.selected_result_index)
        .filter(|statement| !statement.trim().is_empty())
        .cloned()
}

/// 刷新结果时应当重跑的 SQL：优先使用产生当前结果集的完整批次（保留多结果页），
/// 没有批次记录时退回当前结果页对应的语句。
pub(in crate::app) fn refresh_statement(tab: &QueryTabState) -> Option<String> {
    tab.last_execute_batch
        .clone()
        .or_else(|| result_page_statement(tab))
}

/// 追加一个新的结果页并切换到它；历史结果页保留在标签里，可手动关闭。
fn push_query_result(tab: &mut QueryTabState, mut result: QueryResult, statement: String) {
    // 先把当前展示的结果放回它的槽位，保证「数据只在 result 或槽位之一」
    let previous = tab.selected_result_index;
    if let Some(display) = tab.result.take()
        && previous < tab.multi_results.len()
    {
        tab.multi_results[previous] = Some(display);
    }
    tab.multi_results.push(None);
    tab.multi_statements.push(statement);
    tab.result_serials.push(tab.next_result_serial);
    tab.next_result_serial += 1;
    let index = tab.multi_results.len() - 1;
    while tab.result_selections.len() <= index {
        tab.result_selections.push(QueryResultSelectionState::default());
    }
    tab.selected_result_index = index;
    apply_saved_table_sort(&mut result, &mut tab.result_sort);
    tab.result = Some(result);
}

/// 追加语句返回的全部结果集（单结果集时只追加一页），返回新增结果页数。
fn push_query_result_pages(tab: &mut QueryTabState, mut result: QueryResult, statement: String) -> usize {
    if result.result_sets.len() <= 1 {
        push_query_result(tab, result, statement);
        return 1;
    }
    let sets = std::mem::take(&mut result.result_sets);
    let total = sets.len();
    let affected_rows = result.affected_rows;
    let elapsed_ms = result.elapsed_ms;
    let switched_database = result.switched_database.clone();
    let message = result.message.clone();
    for (index, set) in sets.into_iter().enumerate() {
        let page = QueryResult {
            columns: set.columns,
            rows: set.rows,
            affected_rows,
            elapsed_ms,
            message: if index + 1 == total { message.clone() } else { None },
            mongo_types: set.mongo_types,
            switched_database: switched_database.clone(),
            result_sets: Vec::new(),
        };
        push_query_result(tab, page, statement.clone());
    }
    total
}

/// 结果页批量关闭的范围（以右键点击的结果页为锚点）
#[derive(Clone, Copy, PartialEq)]
enum QueryResultCloseScope {
    Current,
    Left,
    Right,
    Others,
    All,
}

/// 关闭结果页并同步语句、选区、当前结果与编辑上下文；被关闭的数据会被真正丢弃。
fn close_query_results(tab: &mut QueryTabState, anchor: usize, scope: QueryResultCloseScope) {
    if tab.multi_results.is_empty() {
        return;
    }
    let previous_selected = tab.selected_result_index;
    let keep = |index: usize| -> bool {
        match scope {
            QueryResultCloseScope::Current => index != anchor,
            QueryResultCloseScope::Left => index >= anchor,
            QueryResultCloseScope::Right => index <= anchor,
            QueryResultCloseScope::Others => index == anchor,
            QueryResultCloseScope::All => false,
        }
    };

    // 先把当前展示结果放回槽位，再统一处理
    if let Some(display) = tab.result.take()
        && previous_selected < tab.multi_results.len()
    {
        tab.multi_results[previous_selected] = Some(display);
    }
    let old_results = std::mem::take(&mut tab.multi_results);
    let old_statements = std::mem::take(&mut tab.multi_statements);
    let old_serials = std::mem::take(&mut tab.result_serials);
    let old_selections = std::mem::take(&mut tab.result_selections);

    let mut results = Vec::new();
    let mut statements = Vec::new();
    let mut serials = Vec::new();
    let mut selections = Vec::new();
    let mut selected_in_new: Option<usize> = None;
    for (index, result) in old_results.into_iter().enumerate() {
        if !keep(index) {
            continue;
        }
        if index == previous_selected {
            selected_in_new = Some(results.len());
        }
        results.push(result);
        if let Some(statement) = old_statements.get(index) {
            statements.push(statement.clone());
        }
        if let Some(serial) = old_serials.get(index) {
            serials.push(*serial);
        }
        if let Some(selection) = old_selections.get(index) {
            selections.push(selection.clone());
        }
    }

    if results.is_empty() {
        // 全部关闭：清空并收缩容量，释放结果占用的内存
        tab.multi_results = Vec::new();
        tab.multi_statements = Vec::new();
        tab.result_serials = Vec::new();
        tab.result_selections = Vec::new();
        tab.selected_result_index = 0;
        tab.next_result_serial = 1;
        tab.result = None;
        tab.edit_context = None;
        tab.pending_edit_context_analysis = false;
        tab.active_bottom_tab = QueryBottomTab::Messages;
        return;
    }

    tab.multi_results = results;
    tab.multi_statements = statements;
    tab.result_serials = serials;
    tab.result_selections = selections;
    tab.selected_result_index = selected_in_new
        .unwrap_or_else(|| anchor.min(tab.multi_results.len().saturating_sub(1)));
    let selected = tab.selected_result_index;
    let mut display = tab
        .multi_results
        .get_mut(selected)
        .and_then(|slot| slot.take());
    if let Some(ref mut display) = display {
        apply_saved_table_sort(display, &mut tab.result_sort);
    }
    tab.result = display;
    // 结果页变化后重新分析可编辑上下文
    tab.pending_edit_context_analysis = true;
    tab.edit_context_pending = true;
}

/// 切换当前展示的结果页。
///
/// 待保存的单元格修改以 `(行号, 列名)` 为键，切换结果会把行数据整体换成
/// 另一条语句的结果，键与记录的对应关系随即失效——保存时会把修改写到
/// 错误的表/行。因此存在未保存修改时拒绝切换，返回 `false`。
fn switch_query_result(tab: &mut QueryTabState, index: usize) -> bool {
    if index == tab.selected_result_index || index >= tab.multi_results.len() {
        return true;
    }
    if tab
        .edit_context
        .as_ref()
        .is_some_and(|ctx| ctx.has_unsaved_changes())
    {
        return false;
    }
    // 把当前展示结果放回槽位，再把目标页的数据移到 result
    let previous = tab.selected_result_index;
    if let Some(display) = tab.result.take()
        && previous < tab.multi_results.len()
    {
        tab.multi_results[previous] = Some(display);
    }
    tab.selected_result_index = index;
    // 不立即清除 edit_context，等新分析完成后再替换，避免布局跳动
    if let Some(mut selected) = tab
        .multi_results
        .get_mut(index)
        .and_then(|slot| slot.take())
    {
        apply_saved_table_sort(&mut selected, &mut tab.result_sort);
        tab.result = Some(selected);
    }
    // 结果页变化后重新分析可编辑上下文
    tab.pending_edit_context_analysis = true;
    true
}

/// 关闭单个结果页。
fn close_query_result(tab: &mut QueryTabState, index: usize) {
    close_query_results(tab, index, QueryResultCloseScope::Current);
}

impl TableFilterOperator {
    const ALL: [Self; 21] = [
        Self::Eq,
        Self::NotEq,
        Self::Lt,
        Self::LtEq,
        Self::Gt,
        Self::GtEq,
        Self::Contains,
        Self::NotContains,
        Self::BeginsWith,
        Self::NotBeginsWith,
        Self::EndsWith,
        Self::NotEndsWith,
        Self::IsNull,
        Self::IsNotNull,
        Self::IsEmpty,
        Self::IsNotEmpty,
        Self::Between,
        Self::NotBetween,
        Self::InList,
        Self::NotInList,
        Self::Custom,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::NotEq => "!=",
            Self::Lt => "<",
            Self::LtEq => "<=",
            Self::Gt => ">",
            Self::GtEq => ">=",
            Self::Contains => tr!("包含"),
            Self::NotContains => tr!("不包含"),
            Self::BeginsWith => tr!("开始是"),
            Self::NotBeginsWith => tr!("开始不是"),
            Self::EndsWith => tr!("结束是"),
            Self::NotEndsWith => tr!("结束不是"),
            Self::IsNull => tr!("是 null"),
            Self::IsNotNull => tr!("不是 null"),
            Self::IsEmpty => tr!("是空的"),
            Self::IsNotEmpty => tr!("不是空的"),
            Self::Between => tr!("介于"),
            Self::NotBetween => tr!("不介于"),
            Self::InList => tr!("在列表"),
            Self::NotInList => tr!("不在列表"),
            Self::Custom => tr!("[自定义]"),
        }
    }

    fn uses_primary_value(self) -> bool {
        !matches!(
            self,
            Self::IsNull | Self::IsNotNull | Self::IsEmpty | Self::IsNotEmpty
        )
    }

    fn uses_secondary_value(self) -> bool {
        matches!(self, Self::Between | Self::NotBetween)
    }

    fn value_hint(self) -> &'static str {
        match self {
            Self::Contains | Self::NotContains => tr!("输入匹配内容"),
            Self::BeginsWith | Self::NotBeginsWith => tr!("输入前缀"),
            Self::EndsWith | Self::NotEndsWith => tr!("输入后缀"),
            Self::Between | Self::NotBetween => tr!("输入起始值"),
            Self::InList | Self::NotInList => tr!("逗号分隔多个值"),
            Self::Custom => tr!("输入原始条件"),
            _ => tr!("输入值"),
        }
    }
}

impl Default for TableFilterState {
    fn default() -> Self {
        Self {
            clauses: vec![TableFilterClause::default()],
        }
    }
}

impl Default for TableFilterClause {
    fn default() -> Self {
        Self {
            joiner: TableFilterJoiner::And,
            column: None,
            column_type: None,
            operator: TableFilterOperator::default(),
            value: String::new(),
            second_value: String::new(),
            enabled: true,
        }
    }
}

impl TableFilterJoiner {
    const ALL: [Self; 2] = [Self::And, Self::Or];

    fn label(self) -> &'static str {
        match self {
            Self::And => "AND",
            Self::Or => "OR",
        }
    }
}















































#[derive(Clone, Copy)]
enum TableCellAlign {
    Left,
    Center,
    Right,
}

struct TableCellDisplay {
    text: String,
    tone: TableCellTone,
    align: TableCellAlign,
    monospace: bool,
}

#[derive(Clone, Copy)]
enum TableCellTone {
    Normal,
    Weak,
    Accent,
}

impl TableCellDisplay {
    fn color(&self, palette: &MacUiPalette) -> Color32 {
        match self.tone {
            TableCellTone::Normal => palette.text,
            TableCellTone::Weak => palette.weak_text,
            TableCellTone::Accent => palette.selection_text,
        }
    }
}






#[derive(Clone, Copy)]
struct MacDialogPalette {
    window_bg: Color32,
    border: Color32,
    section_bg: Color32,
    section_border: Color32,
    input_bg: Color32,
    input_hover_bg: Color32,
    input_active_bg: Color32,
    input_border: Color32,
    title: Color32,
    subtitle: Color32,
    text: Color32,
    weak_text: Color32,
    primary_button_bg: Color32,
    primary_button_stroke: Color32,
    primary_button_text: Color32,
    secondary_button_bg: Color32,
    secondary_button_stroke: Color32,
    secondary_button_text: Color32,
}

impl From<&ui_theme::ThemeColors> for MacDialogPalette {
    fn from(c: &ui_theme::ThemeColors) -> Self {
        Self {
            window_bg: c.dialog_window_bg,
            border: c.dialog_border,
            section_bg: c.dialog_section_bg,
            section_border: c.dialog_section_border,
            input_bg: c.dialog_input_bg,
            input_hover_bg: c.dialog_input_hover_bg,
            input_active_bg: c.dialog_input_active_bg,
            input_border: c.dialog_input_border,
            title: c.dialog_title,
            subtitle: c.dialog_subtitle,
            text: c.dialog_text,
            weak_text: c.dialog_weak_text,
            primary_button_bg: c.dialog_primary_button_bg,
            primary_button_stroke: c.dialog_primary_button_stroke,
            primary_button_text: c.dialog_primary_button_text,
            secondary_button_bg: c.dialog_secondary_button_bg,
            secondary_button_stroke: c.dialog_secondary_button_stroke,
            secondary_button_text: c.dialog_secondary_button_text,
        }
    }
}

fn mac_dialog_palette(dark_mode: bool, dark_variant: ui_theme::DarkVariant, light_variant: ui_theme::LightVariant) -> MacDialogPalette {
    MacDialogPalette::from(&ui_theme::Theme::new(dark_mode, dark_variant, light_variant).colors)
}

fn app_visuals(use_dark_theme: bool, dark_variant: ui_theme::DarkVariant, light_variant: ui_theme::LightVariant) -> egui::Visuals {
    let theme = ui_theme::Theme::new(use_dark_theme, dark_variant, light_variant);
    let c = &theme.colors;
    let mut visuals = if use_dark_theme {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.panel_fill = c.panel_fill;
    visuals.window_fill = c.window_fill;
    visuals.extreme_bg_color = c.extreme_bg;
    visuals.faint_bg_color = c.faint_bg;
    visuals.code_bg_color = c.code_bg;
    visuals.override_text_color = Some(c.text);
    visuals.text_edit_bg_color = Some(Color32::TRANSPARENT);
    visuals.window_stroke = Stroke::new(1.0, c.window_stroke);
    visuals.widgets.noninteractive.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.noninteractive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.noninteractive.bg_stroke = Stroke::NONE;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, c.widget_noninteractive_fg);
    visuals.widgets.inactive.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, c.widget_inactive_stroke);
    visuals.widgets.hovered.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.hovered.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, c.widget_hovered_stroke);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, c.widget_hovered_stroke);
    visuals.widgets.hovered.expansion = 0.0;
    visuals.widgets.active.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.active.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2, c.widget_active_stroke);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, c.widget_active_stroke);
    visuals.widgets.active.expansion = 0.0;
    visuals.widgets.open.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, c.widget_open_stroke);
    visuals.selection.bg_fill = c.egui_selection_bg;
    visuals.selection.stroke = Stroke::new(1.0, c.egui_selection_stroke);

    // 扁平化：去掉圆角和阴影
    visuals.window_corner_radius = egui::CornerRadius::same(2);
    visuals.menu_corner_radius = egui::CornerRadius::same(2);
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(0);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(0);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(0);
    visuals.widgets.open.corner_radius = egui::CornerRadius::same(0);
    visuals.window_shadow = egui::epaint::Shadow::NONE;

    visuals
}





/// 口令类字段保留原始空白，不做 trim。
fn secret_string(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn optional_string(value: &str) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value.trim().to_string())
    }
}


/// 把持久化元数据缓存条目回填到内存 SchemaCache。
/// 表名即使没有列信息也要注册——它是表名补全的数据来源。
pub(crate) fn apply_cached_metadata_entries(
    schema_cache: &mut SchemaCache,
    connection_id: &str,
    entries: &[CachedEntry],
) {
    for entry in entries {
        schema_cache.add_table(
            connection_id,
            entry.database.as_deref(),
            entry.schema.as_deref(),
            entry.table.clone(),
            entry.is_view,
        );
        if let Some(ref db) = entry.database {
            schema_cache.add_database(connection_id, db.clone());
        }
        if let Some(ref schema) = entry.schema {
            schema_cache.add_schema(connection_id, schema.clone());
        }
        if !entry.columns.is_empty() {
            schema_cache.add_columns(
                connection_id,
                entry.database.as_deref(),
                entry.schema.as_deref(),
                entry.table.clone(),
                entry.columns.clone(),
            );
        }
    }
}

/// 从 AI 回复的 Markdown 中提取 SQL 代码块；无代码块时返回 None。
fn extract_sql_code_blocks(content: &str) -> Option<String> {
    const SQL_LANGS: [&str; 7] = ["sql", "mysql", "postgres", "postgresql", "plsql", "tsql", "mongodb"];
    let mut blocks: Vec<String> = Vec::new();
    let mut open: Option<(bool, String)> = None;
    for line in content.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("```") {
            match open.take() {
                None => {
                    let lang = rest.trim().to_ascii_lowercase();
                    let is_sql = lang.is_empty() || SQL_LANGS.iter().any(|sql| lang.starts_with(sql));
                    open = Some((is_sql, String::new()));
                }
                Some((is_sql, buffer)) => {
                    if is_sql && !buffer.trim().is_empty() {
                        blocks.push(buffer.trim().to_string());
                    }
                }
            }
            continue;
        }
        if let Some((_, buffer)) = open.as_mut() {
            buffer.push_str(line);
            buffer.push('\n');
        }
    }
    (!blocks.is_empty()).then(|| blocks.join("\n\n"))
}

fn char_index_to_byte(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

/// 把 AI 生成的内容写回编辑器：有选区时替换选区，否则插入到光标处。
fn insert_text_into_query_editor(tab: &mut QueryTabState, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    // cursor_range 是 display 空间索引，折叠时需映射回 sql 空间
    fn to_sql(tab: &QueryTabState, index: usize) -> usize {
        match &tab.fold_display {
            Some(display) => display.display_to_sql(index),
            None => index,
        }
    }
    let cursor = tab
        .cursor_range
        .map(|range| range.primary.index)
        .unwrap_or(tab.sql.chars().count());
    let (start, end) = match tab.cursor_range {
        Some(range) if !range.is_empty() => (
            to_sql(tab, range.primary.index.min(range.secondary.index)),
            to_sql(tab, range.primary.index.max(range.secondary.index)),
        ),
        _ => (to_sql(tab, cursor), to_sql(tab, cursor)),
    };
    let start_byte = char_index_to_byte(&tab.sql, start);
    let end_byte = char_index_to_byte(&tab.sql, end);
    tab.sql.replace_range(start_byte..end_byte, text);
    tab.extra_cursors.clear();
    tab.column_block = None;
    tab.fold_display_sql_snapshot.clear();
    tab.refresh_folds();
    tab.autocomplete.dismiss();
    tab.autocomplete_cursor_target = Some(start + text.chars().count());
    tab.editor_focus_requested = true;
}


fn is_table_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '`' | '"')
}

/// 取光标处（或左侧紧邻）的对象标识符，返回 (限定名, 表名)：
/// `public.users` → (Some("public"), "users")，`` `users` `` → (None, "users")。
fn table_reference_token_at(sql: &str, char_index: usize) -> Option<(Option<String>, String)> {
    let chars: Vec<char> = sql.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut idx = char_index.min(chars.len());
    if idx >= chars.len() || !is_table_name_char(chars[idx]) {
        if idx == 0 {
            return None;
        }
        idx -= 1;
    }
    if !is_table_name_char(chars[idx]) {
        return None;
    }
    let mut start = idx;
    while start > 0 && is_table_name_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_table_name_char(chars[end]) {
        end += 1;
    }
    let raw: String = chars[start..end].iter().collect();
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, '`' | '"' | '\''))
        .collect();
    let parts: Vec<&str> = cleaned.split('.').filter(|part| !part.is_empty()).collect();
    match parts.len() {
        0 => None,
        1 => Some((None, parts[0].to_string())),
        _ => Some((
            Some(parts[parts.len() - 2].to_string()),
            parts[parts.len() - 1].to_string(),
        )),
    }
}








fn blend_color(left: Color32, right: Color32, right_weight: f32) -> Color32 {
    let clamped = right_weight.clamp(0.0, 1.0);
    let left_weight = 1.0 - clamped;
    let mix = |a: u8, b: u8| ((a as f32 * left_weight) + (b as f32 * clamped)).round() as u8;
    Color32::from_rgba_premultiplied(
        mix(left.r(), right.r()),
        mix(left.g(), right.g()),
        mix(left.b(), right.b()),
        mix(left.a(), right.a()),
    )
}

/// 字段编辑表格（新建表 / 编辑表结构）选中行底色：card_bg 与 selection_bg 中度混合，深浅色主题下均清晰可辨
fn selected_field_row_fill(palette: &MacUiPalette) -> Color32 {
    blend_color(palette.card_bg, palette.selection_bg, 0.5)
}


/// 查询页工具栏按钮：无边框，hover 时显示弱背景高亮（与侧边栏一致）
fn query_toolbar_button(
    ui: &mut egui::Ui,
    label: &str,
    style: ButtonStyle,
) -> egui::Response {
    let response = ui.add(
        egui::Button::new(RichText::new(label).size(style.font_size).color(style.text))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .corner_radius(style.corner_radius)
            .min_size(Vec2::new(style.min_width, style.min_height)),
    );
    if response.hovered() {
        ui.painter().rect_filled(response.rect, style.corner_radius, style.stroke.color.linear_multiply(0.15));
    }
    response
}







/// 带搜索过滤的下拉：打开后直接键入即可按名称过滤，↑/↓ 选择，Enter 确认，Esc 关闭。
fn toolbar_searchable_dropdown(
    ui: &mut egui::Ui,
    id: egui::Id,
    label: &str,
    width: f32,
    items: &[(&str, bool)],
    border_color: Color32,
) -> Option<usize> {
    let palette = mac_ui_palette_from_ui(ui);
    toolbar_dropdown_impl(ui, id, label, width, items, border_color, 22.0, palette.radius_lg, false, true)
}

fn dropdown_filtered_indices(items: &[(&str, bool)], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return (0..items.len()).collect();
    }
    items
        .iter()
        .enumerate()
        .filter(|(_, (label, _))| label.to_lowercase().contains(&q))
        .map(|(index, _)| index)
        .collect()
}


/// 绘制下拉列表的一行（选中态 / hover 态 / 高亮态）。
#[allow(clippy::too_many_arguments)]
fn paint_dropdown_row(
    ui: &mut egui::Ui,
    items: &[(&str, bool)],
    index: usize,
    highlighted: bool,
    row_h: f32,
    palette: &MacUiPalette,
    scroll_to_highlight: bool,
    result: &mut Option<usize>,
) {
    let (item_label, selected) = items[index];
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), row_h),
        egui::Sense::click(),
    );
    let (bg, text_color) = if response.hovered() || highlighted {
        (palette.selection_bg, palette.selection_text)
    } else if selected {
        (palette.subtle_button_bg, palette.accent_button_text)
    } else {
        (Color32::TRANSPARENT, palette.text)
    };
    ui.painter().rect_filled(rect, palette.radius_md, bg);
    ui.painter().text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        item_label,
        FontId::new(palette.fonts.md, FontFamily::Proportional),
        text_color,
    );
    if highlighted && scroll_to_highlight {
        response.scroll_to_me(None);
    }
    if response.clicked() {
        *result = Some(index);
    }
}

/// 从当前预览页数据增量更新各列提示值缓存，仅保留去重数 ≤ 20 的列（排除 NULL）。
/// 缓存在同一表页签内保持稳定，不会因筛选后结果变少而被缩小。
fn update_filter_value_suggestions(tab: &mut TableTabState) {
    const MAX_DISTINCT: usize = 20;
    let Some(ref preview) = tab.preview else { return };
    if preview.rows.is_empty() {
        return;
    }
    // 长文本/二进制类型不适合做筛选推荐
    let long_text_cols: std::collections::HashSet<&str> = tab
        .definition
        .as_ref()
        .map(|def| {
            def.columns
                .iter()
                .filter(|c| is_long_text_type(&c.data_type))
                .map(|c| c.name.as_str())
                .collect()
        })
        .unwrap_or_default();
    let mut map: HashMap<String, HashMap<String, usize>> = tab
        .filter_value_suggestions
        .iter()
        .map(|(col, entries)| {
            (
                col.clone(),
                entries.iter().cloned().collect::<HashMap<String, usize>>(),
            )
        })
        .collect();
    for row in &preview.rows {
        for col in &preview.columns {
            if long_text_cols.contains(col.as_str()) {
                continue;
            }
            if let Some(QueryCellValue::Text(val)) = row.get(col) {
                if !val.is_empty() {
                    *map.entry(col.clone()).or_default().entry(val.clone()).or_insert(0) += 1;
                }
            }
        }
    }
    tab.filter_value_suggestions = map
        .into_iter()
        .filter(|(_, vals)| vals.len() <= MAX_DISTINCT)
        .map(|(col, vals)| {
            let mut entries: Vec<(String, usize)> = vals.into_iter().collect();
            entries.sort_by(|a, b| {
                b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0))
            });
            (col, entries)
        })
        .collect();
}



/// 侧边栏定位图标按钮：白色 SVG 图标 tint 成标题文字色，无边框，hover 显示浅底。
/// 图标绘制位置下移 1px，补偿 CJK 标题字形比几何中心偏下的视觉重心。
fn locate_icon_button(ui: &mut egui::Ui, tint: egui::Color32) -> egui::Response {
    let size = egui::vec2(26.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(rect, ui.visuals().widgets.hovered.corner_radius, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        egui::Image::new(egui::include_image!("../../assets/svg/locate.svg"))
            .fit_to_exact_size(egui::vec2(18.0, 18.0))
            .tint(tint)
            .paint_at(ui, egui::Rect::from_center_size(rect.center() + egui::vec2(0.0, 1.0), egui::vec2(18.0, 18.0)));
    }
    response
}


/// 表信息页 DDL 面板开关图标按钮：白色 SVG tint 成标题色，hover 显示浅底，与侧边栏定位按钮一致
fn summary_ddl_toolbar_button(ui: &mut egui::Ui, tint: egui::Color32) -> egui::Response {
    let size = egui::vec2(26.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(rect, ui.visuals().widgets.hovered.corner_radius, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        egui::Image::new(egui::include_image!("../../assets/svg/layout.svg"))
            .fit_to_exact_size(egui::vec2(18.0, 18.0))
            .tint(tint)
            .paint_at(ui, egui::Rect::from_center_size(rect.center() + egui::vec2(0.0, 1.0), egui::vec2(18.0, 18.0)));
    }
    response
}


/// 测量一组弹窗表单标签中最宽者的像素宽度，作为统一的标签列宽（冒号对齐）
fn dialog_label_width(ui: &egui::Ui, labels: &[&str]) -> f32 {
    let font = FontId::proportional(ui.text_style_height(&egui::TextStyle::Body));
    labels.iter().fold(0.0, |w, label| {
        let galley = ui.fonts_mut(|f| f.layout(label.to_string(), font.clone(), Color32::WHITE, f32::INFINITY));
        w.max(galley.rect.width())
    })
}

/// 弹窗表单的标签：按给定宽度右对齐，让「索引名：」「类型：」「方法：」的冒号对齐
fn dialog_form_label(ui: &mut egui::Ui, text: &str, width: f32) {
    ui.add_sized(
        [width, 0.0],
        egui::Label::new(RichText::new(text).color(ui.visuals().weak_text_color()))
            .halign(egui::Align::RIGHT),
    );
}

/// 弹窗「选择列」整行点击列表：整行可点击、hover 显示背景，选中项左侧勾选标记
fn dialog_column_picker(ui: &mut egui::Ui, names: &[String], selected: &mut Vec<usize>) {
    let palette = mac_ui_palette_from_ui(ui);
    let row_h = 24.0;
    let mut to_remove: Option<usize> = None;
    let mut to_add: Option<usize> = None;
    for (i, name) in names.iter().enumerate() {
        let is_sel = selected.contains(&i);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(rect, 4.0, palette.selection_bg.gamma_multiply(0.3));
        }
        // 勾选标记
        if is_sel {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(rect.left_top() + egui::vec2(2.0, 7.0), egui::vec2(11.0, 11.0)),
                2.0,
                palette.selection_bg,
            );
            ui.painter().text(
                rect.left_center() + egui::vec2(2.0, 0.0),
                Align2::LEFT_CENTER,
                "✓",
                FontId::new(palette.fonts.sm, FontFamily::Proportional),
                palette.selection_text,
            );
        } else {
            ui.painter().rect_stroke(
                egui::Rect::from_min_size(rect.left_top() + egui::vec2(2.0, 7.0), egui::vec2(11.0, 11.0)),
                2.0,
                Stroke::new(1.0, palette.border),
                egui::StrokeKind::Inside,
            );
        }
        // 列名文字
        ui.painter().text(
            rect.left_top() + egui::vec2(20.0, row_h / 2.0),
            Align2::LEFT_CENTER,
            name,
            FontId::new(palette.fonts.base, FontFamily::Proportional),
            palette.text,
        );
        if resp.clicked() {
            if is_sel {
                to_remove = Some(i);
            } else {
                to_add = Some(i);
            }
        }
    }
    if let Some(i) = to_remove {
        selected.retain(|&x| x != i);
    }
    if let Some(i) = to_add {
        selected.push(i);
    }
}


struct TabButtonOutput {
    tab_response: egui::Response,
    tab_clicked: bool,
    close_clicked: bool,
}

/// 渲染菜单项，右侧显示浅色快捷键提示
fn menu_button_with_shortcut(ui: &mut egui::Ui, label: &str, shortcut: &str) -> bool {
    let chrome = mac_ui_palette_from_ui(ui);
    let font_id = FontId::new(chrome.fonts.lg, FontFamily::Proportional);
    let resp = ui.scope(|ui| {
        let mut job = egui::text::LayoutJob::default();
        job.append(label, 0.0, TextFormat { font_id: font_id.clone(), color: chrome.text, ..Default::default() });
        job.append("    ", 0.0, TextFormat { font_id: font_id.clone(), ..Default::default() });
        job.append(shortcut, 0.0, TextFormat { font_id, color: chrome.weak_text, ..Default::default() });
        ui.button(job)
    });
    resp.inner.clicked()
}


/// 带主题色高亮的子菜单按钮：当子菜单展开时父项保持高亮背景，文字变为白色
fn ctx_menu_button(ui: &mut egui::Ui, label: impl Into<egui::WidgetText>, add_contents: impl FnOnce(&mut egui::Ui)) {
    let label: egui::WidgetText = label.into();
    let resp = ui.menu_button(label.clone(), |ui| {
        ctx_menu_style(ui);
        add_contents(ui);
    });
    if resp.inner.is_some() {
        let (dv, lv) = read_theme_variants(ui);
        let colors = ui_theme::Theme::from_visuals(ui.visuals(), dv, lv).colors;
        let palette = mac_ui_palette_from_ui(ui);
        let rect = resp.response.rect;
        ui.painter().rect_filled(rect, 0.0, colors.context_menu_hover);
        let text = label.text();
        if !text.is_empty() {
            let galley = ui.painter().layout_no_wrap(
                text.to_string(),
                FontId::new(palette.fonts.lg, FontFamily::Proportional),
                colors.context_menu_fg,
            );
            let text_pos = rect.left_top() + egui::vec2(10.0, 5.0);
            ui.painter().galley(text_pos, galley, colors.context_menu_fg);
        }
    }
}





/// MySQL 类型建议列表 (类型名, 中文描述)
fn mysql_type_suggestions() -> Vec<(&'static str, &'static str)> {
    vec![
        ("int", tr!("整数, -2^31 ~ 2^31-1")),
        ("varchar(255)", tr!("变长字符串, 0-65535 字节")),
        ("text", tr!("长文本, 最大 65535 字节")),
        ("bigint", tr!("大整数, -2^63 ~ 2^63-1")),
        ("datetime", tr!("日期时间, YYYY-MM-DD HH:MM:SS")),
        ("decimal(10,2)", tr!("定点数, 精确数值")),
        ("float", tr!("浮点数, 单精度")),
        ("double", tr!("双精度, 双精度浮点数")),
        ("char(1)", tr!("定长字符串, 0-255 字节")),
        ("blob", tr!("二进制, 二进制大对象")),
        ("json", tr!("JSON, JSON 数据")),
        ("date", tr!("日期, YYYY-MM-DD")),
        ("time", tr!("时间, HH:MM:SS")),
        ("timestamp", tr!("时间戳, 时间戳")),
        ("tinyint", tr!("小整数, -128 ~ 127")),
        ("smallint", tr!("小整数, -32768 ~ 32767")),
        ("mediumint", tr!("中整数, -8388608 ~ 8388607")),
        ("enum('value1','value2')", tr!("枚举, 枚举值列表")),
        ("set('value1','value2')", tr!("集合, 集合值列表")),
        ("binary(255)", tr!("定长二进制, 0-255 字节")),
        ("varbinary(255)", tr!("变长二进制, 0-65535 字节")),
        ("mediumtext", tr!("中长文本, 最大 16777215 字节")),
        ("longtext", tr!("超长文本, 最大 4294967295 字节")),
        ("tinyblob", tr!("小二进制, 最大 255 字节")),
        ("mediumblob", tr!("中二进制, 最大 16777215 字节")),
        ("longblob", tr!("超长二进制, 最大 4294967295 字节")),
        ("tinytext", tr!("小文本, 最大 255 字节")),
        ("bit(8)", tr!("位类型, 位字段")),
        ("year", tr!("年份, 1901-2155")),
    ]
}

/// PostgreSQL 类型建议列表 (类型名, 中文描述)
fn pg_type_suggestions() -> Vec<(&'static str, &'static str)> {
    vec![
        ("integer", tr!("整数, -2^31 ~ 2^31-1")),
        ("varchar(255)", tr!("变长字符串, 可指定长度")),
        ("text", tr!("文本, 无限长度")),
        ("bigint", tr!("大整数, -2^63 ~ 2^63-1")),
        ("timestamp", tr!("时间戳, 日期时间")),
        ("numeric(10,2)", tr!("精确数值, 可指定精度")),
        ("real", tr!("浮点数, 单精度")),
        ("double precision", tr!("双精度, 双精度浮点数")),
        ("char(1)", tr!("定长字符串, 可指定长度")),
        ("bytea", tr!("二进制, 二进制数据")),
        ("json", tr!("JSON, JSON 数据")),
        ("jsonb", tr!("JSONB, 二进制 JSON")),
        ("boolean", tr!("布尔, TRUE/FALSE")),
        ("date", tr!("日期, YYYY-MM-DD")),
        ("time", tr!("时间, HH:MM:SS")),
        ("smallint", tr!("小整数, -32768 ~ 32767")),
        ("serial", tr!("自增整数, 自动递增")),
        ("bigserial", tr!("自增大整数, 自动递增")),
        ("smallserial", tr!("自增小整数, 自动递增")),
        ("uuid", tr!("UUID, 通用唯一标识符")),
        ("inet", tr!("IP地址, IPv4/IPv6")),
        ("cidr", tr!("网络地址, IP网络")),
        ("macaddr", tr!("MAC地址, 网络MAC地址")),
        ("interval", tr!("时间间隔, 时间差")),
        ("money", tr!("货币, 货币金额")),
        ("xml", tr!("XML, XML数据")),
        ("integer[]", tr!("数组, 整数数组")),
        ("text[]", tr!("数组, 文本数组")),
        ("timestamptz", tr!("带时区时间戳, 日期时间+时区")),
        ("timetz", tr!("带时区时间, 时间+时区")),
        ("bit(8)", tr!("位串, 定长位字段")),
        ("varbit(8)", tr!("变长位串, 位字段")),
        ("tsvector", tr!("全文检索向量, 已分词文本")),
        ("tsquery", tr!("全文检索查询, 查询表达式")),
        ("point", tr!("几何点, 二维坐标")),
    ]
}

/// MongoDB BSON 类型建议列表 (类型名, 中文描述)
fn mongo_type_suggestions() -> Vec<(&'static str, &'static str)> {
    vec![
        ("String", tr!("字符串, 文本数据")),
        ("Int32", tr!("32位整数, -2^31 ~ 2^31-1")),
        ("Int64", tr!("64位整数, -2^63 ~ 2^63-1")),
        ("Double", tr!("双精度浮点数, IEEE 754")),
        ("Boolean", tr!("布尔, true/false")),
        ("ObjectId", tr!("对象ID, 12字节唯一标识")),
        ("Date", tr!("日期时间, UTC 日期时间")),
        ("Array", tr!("数组, 值的有序列表")),
        ("EmbeddedDocument", tr!("嵌入文档, 子文档")),
        ("Binary", tr!("二进制, 二进制数据")),
        ("Decimal128", tr!("128位十进制, 精确数值")),
        ("Timestamp", tr!("时间戳, MongoDB 内部时间戳")),
        ("RegularExpression", tr!("正则表达式, 模式匹配")),
        ("JavaScript", tr!("JavaScript, JS 代码")),
        ("Null", tr!("空值, null")),
    ]
}

/// SQLite 类型建议列表 (类型名, 中文描述) —— 仅保留原生亲和性类型
fn sqlite_type_suggestions() -> Vec<(&'static str, &'static str)> {
    vec![
        ("INTEGER", tr!("整数, 有符号 64 位")),
        ("TEXT", tr!("文本, 字符串")),
        ("REAL", tr!("浮点数, 8 字节 IEEE")),
        ("BLOB", tr!("二进制, 原样存储")),
        ("NUMERIC", tr!("数值, 亲和性类型")),
    ]
}

/// 渲染类型输入框 + 下拉选择，返回是否有变更
fn render_type_input_with_dropdown(
    ui: &mut egui::Ui,
    data_type: &mut String,
    id_source: egui::Id,
    db_kind: core_domain::DatabaseKind,
) -> bool {
    let _palette = mac_ui_palette_from_ui(ui);
    let suggestions = match db_kind {
        core_domain::DatabaseKind::MySql => mysql_type_suggestions(),
        core_domain::DatabaseKind::Postgres => pg_type_suggestions(),
        core_domain::DatabaseKind::MongoDb => mongo_type_suggestions(),
        core_domain::DatabaseKind::Sqlite => sqlite_type_suggestions(),
    };
    let mut changed = false;
    let popup_id = id_source.with("type_popup");

    let resp = ui.add(
        egui::TextEdit::singleline(data_type)
            .font(egui::TextStyle::Monospace)
            .desired_width(f32::INFINITY),
    );

    // 点击时切换下拉
    if resp.clicked() {
        let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
        if open {
            egui::Popup::close_id(ui.ctx(), popup_id);
        } else {
            egui::Popup::open_id(ui.ctx(), popup_id);
        }
    }

    // 渲染下拉
    let mut cursor_target: Option<usize> = None;
    let filter = data_type.to_ascii_uppercase();
    let has_matches = suggestions.iter().any(|(name, desc)| {
        let label = format!("{name} ({desc})");
        filter.is_empty() || name.to_ascii_uppercase().contains(&filter) || label.contains(&filter)
    });

    // 没有匹配项时关闭弹出层
    if !has_matches && egui::Popup::is_id_open(ui.ctx(), popup_id) {
        egui::Popup::close_id(ui.ctx(), popup_id);
    }

    popup_below_widget_styled(ui, popup_id, &resp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(360.0);
        egui::ScrollArea::vertical()
            .id_salt(id_source.with("type_popup_scroll"))
            .auto_shrink([false, false])
            .max_height(300.0)
            .show(ui, |ui| {
                for (name, desc) in &suggestions {
                    let label = format!("{name} ({desc})");
                    if !filter.is_empty() && !name.to_ascii_uppercase().contains(&filter) && !label.contains(&filter) {
                        continue;
                    }
                    if ui.add(egui::Button::selectable(false, &label).wrap_mode(egui::TextWrapMode::Extend)).clicked() {
                        *data_type = (*name).to_string();
                        // 光标放在右括号前面（括号内文字后面）
                        cursor_target = if let Some(close_pos) = name.rfind(')') {
                            Some(close_pos) // 右括号前面
                        } else {
                            Some(name.len())
                        };
                        changed = true;
                        egui::Popup::close_id(ui.ctx(), popup_id);
                    }
                }
            });
    });

    // 设置光标位置
    if let Some(pos) = cursor_target {
        resp.request_focus();
        if let Some(mut state) = egui::widgets::text_edit::TextEditState::load(ui.ctx(), resp.id) {
            let ccursor = egui::text::CCursor::new(pos);
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(ccursor)));
            state.store(ui.ctx(), resp.id);
        }
    }

    // 输入时自动打开下拉
    if resp.changed() && !egui::Popup::is_id_open(ui.ctx(), popup_id) {
        egui::Popup::open_id(ui.ctx(), popup_id);
    }

    changed
}

fn render_query_empty_state(ui: &mut egui::Ui, title: &str, description: &str) {
    let palette = mac_ui_palette_from_ui(ui);
    let width = ui.available_width().max(220.0);
    let height = ui.available_height().max(140.0);
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::centered_and_justified(egui::Direction::TopDown),
        |ui| {
            egui::Frame::new()
                .fill(palette.search_bg)
                .stroke(Stroke::NONE)
                .corner_radius(palette.radius_xl)
                .inner_margin(egui::Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_max_width(320.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(title).strong().color(palette.text));
                        ui.add_space(4.0);
                        ui.small(RichText::new(description).color(palette.weak_text));
                    });
                });
        },
    );
}







/// 跨会话 JSON 的统一信封版本号。
const UI_STATE_VERSION: u32 = 1;

#[derive(serde::Serialize, serde::Deserialize)]
struct VersionedJson<T> {
    version: u32,
    data: T,
}

/// 读取带版本号的结构化界面状态。
///
/// - 新格式 `{ "version": 1, "data": ... }`：版本不符时按默认值处理并告警；
/// - 旧版裸 JSON：继续兼容读取；
/// - 解析失败：记录告警后返回默认值，绝不静默吞掉（至少日志里可见）。
fn load_versioned_json<T: serde::de::DeserializeOwned + Default>(
    services: &AppServices,
    key: &str,
) -> T {
    let Ok(Some(raw)) = services.load_ui_state(key) else {
        return T::default();
    };
    if let Ok(envelope) = serde_json::from_str::<VersionedJson<T>>(&raw) {
        if envelope.version == UI_STATE_VERSION {
            return envelope.data;
        }
        tracing::warn!(key, version = envelope.version, "界面状态版本不匹配，按默认值处理");
        return T::default();
    }
    match serde_json::from_str::<T>(&raw) {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(key, error = %error, "界面状态解析失败，已按默认值处理");
            T::default()
        }
    }
}

fn save_versioned_json<T: serde::Serialize>(services: &AppServices, key: &str, value: &T) {
    let payload = VersionedJson {
        version: UI_STATE_VERSION,
        data: value,
    };
    match serde_json::to_string(&payload) {
        Ok(json) => {
            if let Err(error) = services.save_ui_state(key, &json) {
                tracing::warn!(key, error = %error, "保存界面状态失败");
            }
        }
        Err(error) => tracing::warn!(key, error = %error, "序列化界面状态失败"),
    }
}

/// 等价于已废弃的 `egui::popup_below_widget`，使用新的 `Popup` API 实现。
/// 保持与原实现完全一致的布局/关闭行为，避免迁移改变弹窗交互。
fn popup_below_widget_styled<R>(
    ui: &egui::Ui,
    popup_id: egui::Id,
    widget_response: &egui::Response,
    close_behavior: egui::PopupCloseBehavior,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    egui::Popup::from_response(widget_response)
        .layout(egui::Layout::top_down_justified(egui::Align::LEFT))
        .open_memory(None)
        .close_behavior(close_behavior)
        .id(popup_id)
        .align(egui::RectAlign::BOTTOM_START)
        .width(widget_response.rect.width())
        .show(|ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui)
        })
        .map(|response| response.inner)
}

fn load_query_library(
    services: &AppServices,
    connection_id: &str,
) -> (Vec<(String, String, chrono::DateTime<chrono::Utc>, u128, bool)>, Vec<SavedQueryEntry>, Vec<SavedQueryEntry>) {
    let snapshot = query_library_snapshot(services, connection_id);
    (
        snapshot.history,
        snapshot.saved_queries,
        snapshot.all_saved_queries,
    )
}

fn query_library_snapshot(services: &AppServices, connection_id: &str) -> QueryLibrarySnapshot {
    QueryLibrarySnapshot {
        history: services
            .list_all_query_history(500)
            .unwrap_or_default()
            .into_iter()
            .map(|e| (e.connection_id, e.sql_text, e.executed_at, e.elapsed_ms, e.success))
            .collect(),
        saved_queries: services.list_saved_queries(connection_id).unwrap_or_default(),
        all_saved_queries: services.list_all_saved_queries().unwrap_or_default(),
    }
}

fn load_all_query_history(
    services: &AppServices,
) -> Vec<(String, String, chrono::DateTime<chrono::Utc>, u128, bool)> {
    services.list_all_query_history(500).unwrap_or_default()
        .into_iter()
        .map(|e| (e.connection_id, e.sql_text, e.executed_at, e.elapsed_ms, e.success))
        .collect()
}

fn tab_icon_symbol(tab: &impl TabKindMarker) -> &'static str {
    tab.tab_icon()
}


/// 复制目录（递归）。
fn copy_dir_recursive(
    source: &std::path::Path,
    destination: &std::path::Path,
) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if entry.metadata()?.is_dir() {
            copy_dir_recursive(&path, &target)?;
        } else {
            std::fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

/// 在目标目录中生成不冲突的文件名：`name.sql` → `name - 副本.sql`。
fn unique_dest_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let path = std::path::Path::new(name);
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| name.to_string());
    let extension = path.extension().map(|ext| ext.to_string_lossy().to_string());
    for index in 1..1000 {
        let suffix = if index == 1 {
            tr!(" - 副本").to_string()
        } else {
            tr!(" - 副本 ({})", index)
        };
        let file_name = match &extension {
            Some(extension) => format!("{stem}{suffix}.{extension}"),
            None => format!("{stem}{suffix}"),
        };
        let candidate = dir.join(file_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!(
        "{stem}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or_default()
    ))
}

trait TabKindMarker {
    fn tab_icon(&self) -> &'static str;
}

impl TabKindMarker for QueryTabState {
    fn tab_icon(&self) -> &'static str {
        "⌘"
    }
}

impl TabKindMarker for TableTabState {
    fn tab_icon(&self) -> &'static str {
        "▦"
    }
}

impl TabKindMarker for TableSummaryTabState {
    fn tab_icon(&self) -> &'static str {
        "☰"
    }
}


















/// SQL 编辑器行距：附加在字体行高之上。
/// 文本 line_height、行号 gutter、光标、自动补全锚点共用此值，修改时需保持各处一致以对齐行号。
const QUERY_EDITOR_LINE_SPACING: f32 = 5.0;

#[derive(Clone, Copy)]
struct EditorPalette {
    panel_bg: Color32,
    editor_bg: Color32,
    gutter_bg: Color32,
    current_line_bg: Color32,
    text: Color32,
    line_number: Color32,
    line_number_active: Color32,
    keyword: Color32,
    string: Color32,
    number: Color32,
    comment: Color32,
}

impl From<&ui_theme::ThemeColors> for EditorPalette {
    fn from(c: &ui_theme::ThemeColors) -> Self {
        Self {
            panel_bg: c.editor_panel_bg,
            editor_bg: c.editor_bg,
            gutter_bg: c.editor_gutter_bg,
            current_line_bg: c.editor_current_line_bg,
            text: c.editor_text,
            line_number: c.editor_line_number,
            line_number_active: c.editor_line_number_active,
            keyword: c.editor_keyword,
            string: c.editor_string,
            number: c.editor_number,
            comment: c.editor_comment,
        }
    }
}














// 切换展开/收起：改内存状态 + 产生持久化 action（save_ui_state 由 app 主循环处理）






// ═══════════════════════════════════════════
// 字符集 / 排序规则联动
// ═══════════════════════════════════════════




#[cfg(test)]
mod tests;

