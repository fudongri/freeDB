use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    ZhCn,
    En,
}

impl Locale {
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "en" => Some(Self::En),
            "zh-CN" | "zh" => Some(Self::ZhCn),
            _ => None,
        }
    }

    pub fn to_code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhCn => "zh-CN",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::ZhCn => "中文",
        }
    }

    /// 检测系统语言：非中文环境 → English，否则 → 中文
    pub fn detect_system() -> Self {
        let lang = sys_locale::get_locale().unwrap_or_default();
        if lang.starts_with("zh") {
            Self::ZhCn
        } else {
            Self::En
        }
    }
}

static CURRENT_LOCALE: AtomicU8 = AtomicU8::new(0);

pub fn set_locale(locale: Locale) {
    CURRENT_LOCALE.store(locale as u8, Ordering::Release);
}

pub fn get_locale() -> Locale {
    match CURRENT_LOCALE.load(Ordering::Acquire) {
        1 => Locale::En,
        _ => Locale::ZhCn,
    }
}

#[macro_export]
macro_rules! tr {
    ($key:literal) => {
        $crate::translate($key)
    };
    ($key:literal, $($arg:expr),+ $(,)?) => {
        $crate::translate_fmt($key, &[$($arg.to_string()),+])
    };
}

pub fn translate(key: &'static str) -> &'static str {
    match get_locale() {
        Locale::En => en(key),
        Locale::ZhCn => key,
    }
}

pub fn translate_fmt(key: &'static str, args: &[String]) -> String {
    let template = translate(key);
    let mut result = String::with_capacity(template.len() + args.len() * 8);
    let mut arg_iter = args.iter();
    let mut last_end = 0;
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'}' {
            result.push_str(&template[last_end..i]);
            if let Some(arg) = arg_iter.next() {
                result.push_str(arg);
            }
            i += 2;
            last_end = i;
        } else {
            i += 1;
        }
    }
    result.push_str(&template[last_end..]);
    result
}

fn en(key: &'static str) -> &'static str {
    match key {
        // ── main.rs ──
        "freedb 已在运行中（端口 19919 已被占用）" => "FreeDB is already running (port 19919 is in use)",
        "关于 FreeDB" => "About FreeDB",
        "退出 FreeDB" => "Quit FreeDB",
        "文件" => "File",
        "导入配置" => "Import Config",
        "导出配置" => "Export Config",
        "导入成功：新增 {} 个连接，{} 条查询" => "Imported: {} connections, {} queries",
        "导入失败: {}" => "Import failed: {}",
        "导出配置失败: {}" => "Export failed: {}",
        "查看" => "View",
        "设置" => "Settings",
        "工具" => "Tools",
        "MySQL 慢查询分析" => "MySQL Slow Query Analysis",

        "快捷键速查表" => "Shortcuts",
        "运行日志" => "Logs",
        "切换语言" => "Language",
        "滚动速度" => "Scroll Speed",
        "主题" => "Theme",
        "浅色" => "Light",
        "浅色 · 暖调" => "Light · Warm",
        "浅色 · 冷调" => "Light · Cool",
        "浅色 · 护眼" => "Light · Eye Care",
        "浅色 · 柔灰" => "Light · Soft Gray",
        "深色" => "Dark",
        "深色 · 冷调" => "Dark · Cool",
        "深色 · 柔和" => "Dark · Soft",
        "深色 · 暖调" => "Dark · Warm",
        "深色 · 层次" => "Dark · Layered",
        "慢" => "Slow",
        "快" => "Fast",
        "默认" => "Default",

        // ── app.rs toolbar / menus ──
        "新建连接" => "New Connection",
        "新建查询" => "New Query",
        "在选中对象上新建查询" => "New query on selected item",
        "仅活跃" => "Active",
        "切换侧边栏" => "Toggle Sidebar",
        "折叠侧边栏 ({}+1)" => "Collapse Sidebar ({}+1)",
        "展开侧边栏 ({}+1)" => "Expand Sidebar ({}+1)",
        "搜索" => "Search",
        "新建数据库" => "New Database",
        "数据库名称" => "Database Name",
        "编辑连接" => "Edit Connection",
        "复制连接" => "Duplicate Connection",
        "关闭连接" => "Close Connection",
        "删除连接" => "Delete Connection",
        "刷新" => "Refresh",
        // ── 右侧文件面板 ──
        "收起文件面板" => "Collapse Files Panel",
        "切换文件夹" => "Change Folder",
        "打开文件夹" => "Open Folder",
        "选择一个文件夹作为项目根" => "Choose a folder as the project root",
        "没有 .sql 文件" => "No .sql files",
        "在文件夹中显示" => "Show in Folder",
        "复制路径" => "Copy Path",
        "文件已被外部修改" => "File Modified Externally",
        "{} 已被其他程序修改。请选择保留编辑器内容并覆盖磁盘，或重新加载磁盘内容。" => "{} was modified by another program. Keep your edits and overwrite the file, or reload it from disk.",
        "覆盖磁盘" => "Overwrite File",
        "重新加载" => "Reload",
        "保存文件失败: {}" => "Failed to save file: {}",
        "无法读取文件 {}: {}" => "Failed to read file {}: {}",
        "自动保存失败: {}" => "Auto-save failed: {}",
        // ── 文件管理（右键菜单） ──
        "新建文件夹" => "New Folder",
        "新建 SQL 文件" => "New SQL File",
        "粘贴" => "Paste",
        "已复制 {}" => "Copied {}",
        "已粘贴 {} 项" => "Pasted {} item(s)",
        "粘贴失败: {}" => "Paste failed: {}",
        "已删除 {}" => "Deleted {}",
        "删除失败: {}" => "Delete failed: {}",
        "已重命名为 {}" => "Renamed to {}",
        "已新建文件夹 {}" => "Created folder {}",
        "已新建文件 {}" => "Created file {}",
        "名称不能为空" => "Name cannot be empty",
        "名称不能包含路径分隔符" => "Name cannot contain path separators",
        "名称无效" => "Invalid name",
        "已存在同名项" => "An item with this name already exists",
        "确认删除 {} ？该操作不可撤销。" => "Delete {}? This cannot be undone.",
        "删除文件夹会同时删除其中所有文件。" => "Deleting the folder also deletes all files inside it.",
        "例如：归档脚本" => "e.g. archive_scripts",
        "例如：daily_report.sql" => "e.g. daily_report.sql",
        // ── 查询结果面板 ──
        "隐藏结果面板" => "Hide Results Panel",
        "结果面板" => "Results Panel",
        "重新打开查询结果面板" => "Reopen the query results panel",
        "关闭该结果" => "Close this result",
        "主键" => "Primary Key",
        "在 Schema 中新建查询" => "New Query in Schema",
        "在库中新建查询" => "New Query in Database",
        "在视图上新建查询" => "New Query on View",
        "在表上新建查询" => "New Query on Table",
        "在集合上新建查询" => "New Query on Collection",
        "查看表定义" => "View Table Definition",
        "查看视图定义" => "View View Definition",
        "查看集合定义" => "View Collection Definition",
        "在新标签页中打开" => "Open in New Tab",
        "重命名视图" => "Rename View",
        "重命名表" => "Rename Table",
        "重命名集合" => "Rename Collection",
        "删除视图" => "Delete View",
        "删除表" => "Delete Table",
        "删除集合" => "Delete Collection",
        "清空表" => "Clear Table",
        "清空集合" => "Clear Collection",
        "复制表 ▸" => "Copy Table ▸",
        "复制集合 ▸" => "Copy Collection ▸",
        "复制视图 ▸" => "Copy View ▸",
        "复制名称" => "Copy Name",
        "复制" => "Copy",
        "新建 Schema" => "New Schema",
        "Schema 名称" => "Schema Name",
        "重命名数据库" => "Rename Database",
        "重命名 Schema" => "Rename Schema",
        "新名称" => "New Name",
        "转储数据 ▸" => "Dump Data \u{25B8}",
        "仅结构" => "Structure Only",
        "结构和数据" => "Structure and Data",
        "查看所有表信息" => "View All Tables Info",
        "查看所有集合信息" => "View All Collections Info",
        "查看所有模式" => "View All Schemas",
        "搜索模式名..." => "Search schema name...",
        "正在刷新模式列表..." => "Refreshing schema list...",
        "加载中..." => "Loading...",
        "暂无数据" => "No data",
        "搜索表名..." => "Search table name...",
        "搜索集合名..." => "Search collection name...",
        "搜索存储过程名..." => "Search procedure name...",
        "搜索函数名..." => "Search function name...",
        "已选 {} 个" => "{} selected",
        "共 {} 个表" => "{} tables total",
        "共 {} 个集合" => "{} collections total",
        "共 {} 个存储过程" => "{} procedures total",
        "共 {} 个函数" => "{} functions total",
        "共 {} 个模式" => "{} schemas total",
        "查看表信息" => "View Table Info",
        "筛选 {} 个" => "{} filtered",
        "打开 {} 个表" => "Open {} tables",
        "打开 {} 个集合" => "Open {} collections",
        "清空 {} 个表" => "Truncate {} tables",
        "清空 {} 个集合" => "Truncate {} collections",
        "删除 {} 个表" => "Delete {} tables",
        "删除 {} 个集合" => "Delete {} collections",
        "转储 ▸" => "Dump \u{25B8}",
        "删除数据库" => "Delete Database",
        "删除 Schema" => "Delete Schema",
        "新建表" => "New Table",
        "新建集合" => "New Collection",
        "关闭" => "Close",
        "关闭其他" => "Close Others",
        "关闭当前" => "Close Current",
        "关闭左侧" => "Close Tabs to the Left",
        "关闭右侧" => "Close Tabs to the Right",
        "关闭所有" => "Close All",
        "关闭右侧标签" => "Close Tabs to the Right",
        "关闭左侧标签" => "Close Tabs to the Left",
        "关闭全部" => "Close All",
        "移动到最右侧" => "Move to Rightmost",
        "移动到最左侧" => "Move to Leftmost",
        "欢迎使用 FreeDB" => "Welcome to FreeDB",
        "从左侧选择一个数据库连接开始，或新建一个连接" => "Select a database connection on the left, or create a new one",
        "执行全部" => "Execute All",
        "执行全部 ({}+R)" => "Execute All ({}+R)",
        "停止" => "Stop",
        "历史" => "History",
        "保存查询" => "Save Query",
        "保存查询 ({}+S)" => "Save Query ({}+S)",
        "美化" => "Format",
        "解释" => "Explain",
        "EXPLAIN 执行计划" => "Explain execution plan",
        "执行计划" => "Execution Plan",
        "连接" => "Connection",
        "数据库" => "Database",
        "请选择连接" => "Select a connection",
        "请选择数据库" => "Select a database",
        "已选择数据库: {}" => "Selected database: {}",
        "(无)" => "(none)",
        "\u{25BC} 折叠底部面板" => "\u{25BC} Collapse bottom panel",
        "\u{25B2}  展开底部面板" => "\u{25B2}  Expand bottom panel",
        "{} 列 / {} 行 / {} ms" => "{} cols / {} rows / {} ms",
        "结果 {}/{} \u{2014} {}" => "Result {}/{} \u{2014} {}",
        "等待执行" => "Waiting for execution",
        "{} 条消息" => "{} messages",
        "{} 条历史" => "{} history",
        "暂无查询结果" => "No query results yet",
        "执行一条查询语句后，结果会显示在这里" => "Run a query to see results here",
        "暂无执行历史" => "No execution history",
        "执行过的语句会显示在这里，方便再次使用" => "Executed statements will appear here for reuse",
        "清空历史" => "Clear History",
        "执行时间" => "Time",
        "耗时" => "Duration",
        "状态" => "Status",
        "操作" => "Actions",
        "语句" => "Statement",
        "成功" => "Success",
        "失败" => "Failure",
        "字段" => "Columns",
        "索引" => "Indexes",
        "语句预览" => "Statement Preview",
        "表名:" => "Table:",
        "集合名:" => "Collection:",
        "请输入表名" => "Enter table name",
        "引擎:" => "Engine:",
        "字符集:" => "Charset:",
        "创建中..." => "Creating...",
        "\u{1F4BE} 保存" => "\u{1F4BE} Save",
        "添加字段" => "Add Column",
        "插入字段" => "Insert Column",
        "\u{FF0B} 添加索引" => "+ Add Index",
        "字段名" => "Column Name",
        "类型" => "Type",
        "表名" => "Table Name",
        "集合名" => "Collection Name",
        "行数" => "Row Count",
        "文档数" => "Document Count",
        "总大小" => "Total Size",
        "数据大小" => "Data Size",
        "索引大小" => "Index Size",
        "引擎" => "Engine",
        "创建时间" => "Created At",
        "非空" => "Not Null",
        "自增" => "Auto Inc",
        "默认值" => "Default",
        "注释" => "Comment",
        "索引名" => "Index Name",
        "包含列" => "Columns",
        "创建索引" => "Create Index",
        "索引名：" => "Index Name:",
        "选择列：" => "Select Columns:",
        "确定" => "OK",
        "取消" => "Cancel",
        "筛选" => "Filter",
        "排序" => "Sort",
        "已启用" => "Enabled",
        "已禁用" => "Disabled",
        "导出 \u{25BE}" => "Export \u{25BE}",

        // ── app.rs status messages ──
        "就绪" => "Ready",
        "刷新连接失败: {}" => "Failed to refresh connections: {}",
        "已关闭 {}" => "Closed {}",
        "正在连接 {}..." => "Connecting {}...",
        "加载 schema 数据失败: {}" => "Failed to load schema data: {}",
        "获取数据库列表失败: {}" => "Failed to get database list: {}",
        "已刷新连接 {}" => "Refreshed connection {}",
        "加载连接失败: {}" => "Failed to load connection: {}",
        "加载连接中断" => "Connection loading interrupted",
        "已加载节点" => "Node loaded",
        "加载节点失败: {}" => "Failed to load node: {}",
        "执行完成" => "Executed",
        "执行失败" => "Execution failed",
        "查询执行中断" => "Query execution interrupted",
        "表预览已刷新: {} 行, {} ms" => "Table preview refreshed: {} rows, {} ms",
        "表预览刷新失败" => "Table preview refresh failed",
        "加载失败：任务异常终止" => "Load failed: task terminated abnormally",
        "已清除选择" => "Selection cleared",
        "已复制 {} 列, {} 行" => "Copied {} cols, {} rows",
        "已复制 {} 行, {} 列" => "Copied {} rows, {} cols",
        "操作成功" => "Operation succeeded",
        "操作失败: {}" => "Operation failed: {}",
        "已切换为 {}" => "Switched to {}",
        "已折叠连接 {}" => "Collapsed connection {}",
        "已折叠全部连接" => "Collapsed all connections",
        "正在刷新..." => "Refreshing...",
        "正在刷新表信息..." => "Refreshing table info...",
        "正在刷新集合信息..." => "Refreshing collection info...",
        "连接测试成功" => "Connection test succeeded",
        "连接测试失败: {}" => "Connection test failed: {}",
        "连接已保存" => "Connection saved",
        "连接已删除" => "Connection deleted",
        "删除连接失败: {}" => "Failed to delete connection: {}",
        "保存连接失败: {}" => "Failed to save connection: {}",
        "当前已有语句正在执行" => "A statement is already running",
        "请先选择一个连接" => "Please select a connection first",
        "请先选中要执行的语句" => "Please select a statement to execute",
        "未执行：请先在编辑器中选中要执行的语句" => "Not executed: select a statement in the editor first",
        "没有可执行的语句" => "No executable statement found",
        "没有可重新执行的查询" => "No query to re-run",
        "重新执行查询" => "Re-run query",
        "只读" => "Read-only",
        "未执行：未检测到选中语句" => "Not executed: no selected statement detected",
        "正在执行..." => "Executing...",
        "已取消" => "Cancelled",
        "当前没有可导出的结果" => "No results to export",
        "导出 Excel" => "Export to Excel",
        "已导出到 {}" => "Exported to {}",
        "导出失败: {}" => "Failed to export: {}",
        "正在生成转储…" => "Generating dump...",
        "转储已保存到 {}" => "Dump saved to {}",
        "写入文件失败: {}" => "Failed to write file: {}",
        "转储失败: {}" => "Dump failed: {}",
        "转储任务异常终止" => "Dump task aborted",
        "已刷新当前表数据" => "Table data refreshed",
        "已刷新连接列表" => "Connection list refreshed",
        "已停止执行" => "Execution stopped",
        "表结构已更新" => "Table structure updated",
        "正在应用表结构变更..." => "Applying table structure changes...",
        "正在执行…" => "Executing...",
        "表结构变更失败: {}" => "Table structure change failed: {}",
        "没有可保存的语句" => "No statement to save",
        "保存失败：当前编辑器为空" => "Save failed: editor is empty",
        "已更新保存查询" => "Saved query updated",
        "更新查询失败: {}" => "Failed to update query: {}",
        "已保存当前查询" => "Query saved",
        "已保存查询：{}" => "Query saved: {}",
        "保存查询失败: {}" => "Failed to save query: {}",
        "已重命名保存的查询" => "Saved query renamed",
        "已重命名查询：{}" => "Query renamed: {}",
        "重命名查询失败: {}" => "Failed to rename query: {}",
        "删除保存查询已过期，请重新操作" => "Delete operation expired, please retry",
        "已删除保存的查询" => "Saved query deleted",
        "已删除保存查询：{}" => "Deleted saved query: {}",
        "删除保存查询失败: {}" => "Failed to delete saved query: {}",
        "{}，影响 {} 行" => "{}, {} row(s) affected",
        "执行失败: {}" => "Execution failed: {}",
        "正在创建表..." => "Creating table...",
        "创建表成功" => "Table created",
        "创建表失败: {}" => "Failed to create table: {}",
        "没有待保存的修改" => "No pending changes to save",
        "无法构建 WHERE 条件" => "Cannot build WHERE condition",
        "已保存 {} 处修改" => "Saved {} change(s)",
        "正在保存 {} 处修改到数据库，请稍候..." => "Saving {} change(s) to database, please wait...",
        "部分保存：成功 {}，有失败" => "Partial save: {} succeeded, some failed",
        "视图暂不支持新增记录" => "Adding rows to views is not yet supported",
        "当前没有新增记录" => "No new records to add",
        "请至少填写一个字段后再保存" => "Please fill at least one field before saving",
        "新增记录成功" => "Record added",
        "视图暂不支持删除记录" => "Deleting rows from views is not yet supported",
        "无法定位当前记录，不能直接删除" => "Cannot locate current record for deletion",
        "删除 {} 条记录成功" => "Deleted {} record(s)",
        "删除记录成功" => "Record deleted",
        "请先选择要删除的记录" => "Please select records to delete first",
        "删除确认已过期，请重新选择记录" => "Delete confirmation expired, please reselect records",
        "已复制 {} 条记录的 INSERT 语句" => "Copied INSERT for {} record(s)",
        "已复制为 INSERT 语句" => "Copied as INSERT",
        "已复制 {} 条记录的 UPDATE 语句" => "Copied UPDATE for {} record(s)",
        "已复制为 UPDATE 语句" => "Copied as UPDATE",
        "已复制 {} 条记录的 updateOne 命令" => "Copied updateOne for {} record(s)",
        "已复制为 updateOne 命令" => "Copied as updateOne command",
        "已复制 {} 条记录的 insertMany 命令" => "Copied insertMany for {} record(s)",
        "已复制为 insertOne 命令" => "Copied as insertOne command",
        "已复制 {} 条记录" => "Copied {} record(s)",
        "已复制数据" => "Data copied",
        "请先选择一个连接后再保存查询" => "Select a connection before saving query",
        "排序更新失败: {}" => "Sort update failed: {}",

        // ── app.rs table context menu ──
        "刷新 ({}+R)" => "Refresh ({}+R)",
        "新增" => "Add Row",

        // ── app.rs result tabs ──
        "结果" => "Result",
        "消息" => "Messages",
        "结果{}" => "Result {}",

        // ── app.rs dialog placeholders ──
        "保存" => "Save",
        "文件路径" => "File Path",
        "浏览..." => "Browse...",
        "新建空库" => "New Empty Database",
        "新建空库：选择保存位置即可创建新的 SQLite 数据库文件" => "New empty database: choose a save location to create a new SQLite database file",

        // ── driver-mysql.rs ──
        "MySQL 表格编辑将在后续迭代中补全" => "MySQL table editing will be available in a future release",
        "MySQL 不支持重命名数据库" => "MySQL does not support renaming databases",
        "MySQL 不支持 Schema" => "MySQL does not support schemas",
        "语句执行成功" => "Statement executed successfully",

        // ── driver-postgres.rs ──
        "PostgreSQL 表格编辑将在后续迭代中补全" => "PostgreSQL table editing will be available in a future release",

        // ── driver-sqlite.rs ──
        "SQLite 需要文件路径" => "SQLite requires a file path",
        "SQLite 文件不存在: {}" => "SQLite file does not exist: {}",
        "SQLite 表格编辑请在数据视图中直接修改后保存" => "SQLite table editing: modify directly in the data view and save",
        "SQLite 是单文件数据库，无需创建数据库" => "SQLite is a single-file database; no database creation is needed",
        "SQLite 是单文件数据库，无需重命名数据库" => "SQLite is a single-file database; renaming databases is not needed",
        "SQLite 是单文件数据库，无需删除数据库" => "SQLite is a single-file database; deleting databases is not needed",
        "SQLite 不支持 Schema" => "SQLite does not support schemas",

        // ── app.rs 慢查询分析 ──
        "导入日志文件" => "Import Log File",
        "读取文件失败" => "Failed to read file",
        "聚合统计" => "Aggregated Stats",
        "原始日志条目" => "Raw Log Entries",
        "sql执行次数" => "Exec Count",
        "平均执行时间(s)" => "Avg Exec Time(s)",
        "平均等待锁的时间(s)" => "Avg Lock Time(s)",
        "平均结果行统计数量" => "Avg Rows Sent",
        "平均扫描的行数量" => "Avg Rows Examined",
        "#" => "#",
        "示例 SQL:" => "Example SQL:",
        "点击「导入日志文件」加载 MySQL 慢查询日志" => "Click Import Log File to load MySQL slow query log",
        "无日志数据，请先导入文件" => "No log data, import a file first",
        "共" => "Total",
        "扫描行数" => "Rows Examined",
        "首次出现" => "First Seen",
        "最后出现" => "Last Seen",
        "发送行数" => "Rows Sent",
        "执行语句" => "Statement",
        "语句类型" => "Statement Type",
        "发生时间" => "Time",
        "执行时间(s)" => "Query Time(s)",
        "等待锁时间" => "Lock Time",
        "结果行数" => "Rows Sent",
        "所属数据库" => "Database",
        "账号" => "Account",
        "IP地址" => "IP Address",
        "其他" => "Other",
        "DDL/管理" => "DDL/Admin",

        // ── driver-mongodb.rs ──
        "MongoDB 表格编辑将在后续迭代中补全" => "MongoDB collection editing will be available in a future release",
        "MongoDB 不支持重命名数据库" => "MongoDB does not support renaming databases",
        "MongoDB 不支持 Schema" => "MongoDB does not support schemas",
        "已切换到数据库: {}" => "Switched to database: {}",
        "已删除集合: {}" => "Dropped collection: {}",
        "已插入 1 条记录，_id: {}" => "Inserted 1 record, _id: {}",
        "已插入 {} 条记录" => "Inserted {} record(s)",
        "已删除 {} 条记录" => "Deleted {} record(s)",
        "已更新 {} 条记录" => "Updated {} record(s)",
        "已创建集合: {}" => "Created collection: {}",
        "dropIndex 需要一个索引名称参数" => "dropIndex requires an index name argument",
        "已删除索引: {}" => "Dropped index: {}",
        "已删除集合 {} 的所有索引" => "Dropped all indexes on collection {}",
        "已创建索引" => "Index created",
        "已创建 {} 个索引" => "Created {} index(es)",
        "replaceOne 需要 filter 参数" => "replaceOne requires a filter argument",
        "replaceOne 需要 replacement 参数" => "replaceOne requires a replacement argument",
        "已替换 {} 条记录" => "Replaced {} record(s)",
        "findOneAndUpdate 需要 filter 和 update 两个参数" => "findOneAndUpdate requires filter and update arguments",
        "findOneAndReplace 需要 filter 和 replacement 两个参数" => "findOneAndReplace requires filter and replacement arguments",
        "renameCollection 需要新集合名称" => "renameCollection requires a new collection name",
        "已将集合重命名为: {}" => "Renamed collection: {}",
        "查询完成，返回 {} 条记录" => "Query returned {} record(s)",
        "EXPLAIN 不支持的方法: {}" => "EXPLAIN does not support method: {}",
        "该数据库不支持 SHOW PROCESSLIST" => "SHOW PROCESSLIST is not supported for this database",
        "该数据库不支持查看存储过程/函数定义" => "This database does not support viewing procedure/function definitions",
        "查看存储过程定义" => "View Procedure Definition",
        "查看函数定义" => "View Function Definition",
        "在存储过程上新建查询" => "New Query on Procedure",
        "在函数上新建查询" => "New Query on Function",
        "删除存储过程" => "Delete Procedure",
        "删除函数" => "Delete Function",
        "存储过程" => "Procedure",
        "函数" => "Function",
        "正在加载定义..." => "Loading definition...",
        "请先在表格中选择一个对象" => "Select an object in the table first",
        "当前对象没有可展示的 DDL" => "No DDL available for this object",
        "无法解析 MongoDB 命令。支持的语法: show dbs, show collections, db.<collection>.find(), db.<collection>.aggregate([])" => "Cannot parse MongoDB command. Supported syntax: show dbs, show collections, db.<collection>.find(), db.<collection>.aggregate([])",
        "insertOne 需要一个文档参数" => "insertOne requires a document parameter",
        "updateOne 需要 filter 和 update 两个参数" => "updateOne requires both filter and update parameters",
        "updateMany 需要 filter 和 update 两个参数" => "updateMany requires both filter and update parameters",
        "createCollection 需要集合名称" => "createCollection requires a collection name",
        "JSON 解析错误: {}" => "JSON parse error: {}",

        // ── app-services.rs ──
        "测试连接需要密码" => "Password is required to test the connection",
        "连接名称不能为空" => "Connection name cannot be empty",
        "连接名称 \"{}\" 已存在" => "Connection name \"{}\" already exists",
        "主机地址不能为空" => "Host address cannot be empty",
        "用户名不能为空" => "Username cannot be empty",
        "SQLite 文件路径不能为空" => "SQLite file path cannot be empty",
        "语句内容不能为空" => "Statement content cannot be empty",
        "查询名称不能为空" => "Query name cannot be empty",
        "未命名查询" => "Untitled Query",

        // ── autocomplete.rs ──
        "列 · {}" => "Column · {}",
        "关键字" => "Keyword",

        // ── app.rs extra (previously untranslated) ──
        "已复制 ✓" => "Copied ✓",
        "✎ 编辑表结构" => "✎ Edit Structure",
        "● 有未保存的修改" => "● Unsaved Changes",
        "💾 保存 (Enter)" => "💾 Save (Enter)",
        "✕ 取消 (Esc)" => "✕ Cancel (Esc)",
        "重置为 1000" => "Reset to 1000",
        "暂无 DDL" => "No DDL",
        "正在加载 DDL..." => "Loading DDL...",
        "🔍 当前语句执行计划" => "🔍 Explain Current Statement Plan",
        "是 null" => "is null",
        "不是 null" => "is not null",
        "设置为 NULL" => "Set to NULL",
        "设置为 NULL ({})" => "Set to NULL ({})",
        "直接连接" => "Direct Connection",
        "副本集名称" => "Replica Set Name",
        "自定义 URI" => "Custom URI",
        "填写 URI 后将忽略主机/端口/用户等字段，可直接粘贴 mongodb+srv:// 连接字符串" => "When URI is set, host/port/user fields are ignored. Paste mongodb+srv:// connection strings here",
        "浮点数, 单精度" => "FLOAT, single precision",
        "定点数, 精确数值" => "DECIMAL, exact numeric",
        "二进制, 二进制数据" => "BINARY, binary data",
        "双精度, 双精度浮点数" => "DOUBLE, double precision",
        "变长字符串, 可指定长度" => "VARCHAR, variable length",
        "中长文本, 最大 16777215 字节" => "MEDIUMTEXT, max 16MB",
        "小二进制, 最大 255 字节" => "TINYBLOB, max 255B",
        "小文本, 最大 255 字节" => "TINYTEXT, max 255B",
        "位类型, 位字段" => "BIT, bit field",
        "超长文本, 最大 4294967295 字节" => "LONGTEXT, max 4GB",
        "超长二进制, 最大 4294967295 字节" => "LONGBLOB, max 4GB",
        "长文本, 最大 65535 字节" => "TEXT, max 64KB",
        "小整数, -128 ~ 127" => "TINYINT, -128 ~ 127",
        "整数, -2^31 ~ 2^31-1" => "INT, -2^31 ~ 2^31-1",
        "大整数, -2^63 ~ 2^63-1" => "BIGINT, -2^63 ~ 2^63-1",
        "小整数, -32768 ~ 32767" => "SMALLINT, -32768 ~ 32767",
        "中整数, -8388608 ~ 8388607" => "MEDIUMINT, -8388608 ~ 8388607",
        "定长字符串, 0-255 字节" => "CHAR, 0-255 bytes",
        "变长字符串, 0-65535 字节" => "VARCHAR, 0-65535 bytes",
        "年份, 1901-2155" => "YEAR, 1901-2155",
        "时间, HH:MM:SS" => "TIME, HH:MM:SS",
        "网络地址, IP网络" => "INET, IP network",
        "布尔, TRUE/FALSE" => "BOOL, TRUE/FALSE",
        "日期, YYYY-MM-DD" => "DATE, YYYY-MM-DD",
        "日期时间, YYYY-MM-DD HH:MM:SS" => "DATETIME, YYYY-MM-DD HH:MM:SS",
        "正在加载索引..." => "Loading indexes...",
        "正在加载表数据..." => "Loading table data...",
        "[自定义]" => "[Custom]",
        "[DEBUG] 开始加载连接树" => "[DEBUG] Loading connection tree",
        "[DEBUG] 开始加载节点子级" => "[DEBUG] Loading node children",
        "关闭搜索/取消选择" => "Close search / Deselect",
        "IP地址, IPv4/IPv6" => "INET, IPv4/IPv6",
        "JSON, JSON 数据" => "JSON",
        "JSONB, 二进制 JSON" => "JSONB, binary JSON",
        "MAC地址, 网络MAC地址" => "MACADDR, network MAC",
        "UUID, 通用唯一标识符" => "UUID",
        "XML, XML数据" => "XML",

        // ── app.rs 更多缺失翻译 ──
        "没有匹配的保存查询" => "No matching saved queries",
        "重命名" => "Rename",
        "删除" => "Delete",
        "加载" => "Load",
        "保存失败：查询名称不能为空" => "Save failed: query name cannot be empty",
        "查询" => "Query",
        "主机" => "Host",
        "密码" => "Password",
        "用户名" => "Username",
        "端口" => "Port",
        "保存密码" => "Save Password",
        "保存连接" => "Save Connection",
        "测试连接" => "Test Connection",
        "（默认）" => "(default)",
        "默认数据库" => "Default Database",
        "验证数据库" => "Auth Database",
        "默认数据库为必填项" => "Default database is required",
        "名称" => "Name",
        "限制" => "Limit",
        "开启限制" => "Enable Limit",
        "关闭限制" => "Disable Limit",
        "条记录（每页）" => "records per page",
        "列" => "Columns",
        "列 {}" => "Column {}",
        "数据" => "Data",
        "结构" => "Structure",
        "排序规则" => "Collation",
        "字符集" => "Charset",
        "显示列" => "Show Columns",
        "暂无索引" => "No indexes",
        "暂无索引信息" => "No index info",
        "暂无结构信息" => "No structure info",
        "暂无预览数据" => "No preview data",
        "刷新数据" => "Refresh Data",
        "正在刷新连接 {}..." => "Refreshing connection {}...",
        "已刷新 {}" => "Refreshed {}",
        "正在加载表结构..." => "Loading table structure...",
        "搜索表格内容…" => "Search table content...",
        "无匹配" => "No match",
        "无变更" => "No changes",
        "💾 保存新增" => "💾 Save New Row",
        "✕ 取消新增" => "✕ Cancel New Row",
        "添加记录" => "Add Record",
        "删除记录" => "Delete Record",
        "删除选中 {} 条记录" => "Delete {} selected record(s)",
        "删除字段" => "Delete Column",
        "删除索引" => "Delete Index",
        "增加索引" => "Add Index",
        "＋ 增加索引" => "+ Add Index",
        "来源" => "Source",
        "方法" => "Method",
        "类型：" => "Type:",
        "方法：" => "Method:",
        "复制全部" => "Copy All",
        "复制数据" => "Copy Data",
        "带表头复制" => "Copy with Headers",
        "不带表头复制" => "Copy without Headers",
        "复制为 INSERT 语句" => "Copy as INSERT",
        "复制为 updateOne 命令" => "Copy as updateOne command",
        "复制为 UPDATE 语句" => "Copy as UPDATE",
        "复制选中 {} 条数据" => "Copy {} selected rows",
        "已复制预览语句" => "Preview statement copied",
        "完整复制" => "Full Copy",
        "忽略主键复制" => "Copy Without PK",
        "复制整列为" => "Copy Column As",
        "复制列值" => "Copy Column Values",
        "复制为 IN 子句" => "Copy as IN Clause",
        "复制为 JSON" => "Copy as JSON",
        "已复制列数据" => "Column values copied",
        "已复制为 JSON" => "Copied as JSON",
        "已复制 IN 条件" => "IN clause copied",
        "已保存查询" => "Saved Queries",
        "更新" => "Update",
        "更新查询" => "Update Query",
        "重命名查询" => "Rename Query",
        "空查询" => "Empty Query",
        "应用" => "Apply",
        "应用筛选 ({}+R)" => "Apply Filter ({}+R)",
        "应用排序 ({}+R)" => "Apply Sort ({}+R)",
        "升序" => "Ascending",
        "降序" => "Descending",
        "添加排序字段" => "Add Sort Field",
        "筛选: {}" => "Filter: {}",
        "记录 {}" => "Record {}",
        "耗时 {} ms" => "{} ms",
        "当前连接: {}" => "Current connection: {}",
        "当前条件无需输入值" => "No value needed for this condition",
        "当前语句没有结果集" => "No result set for this statement",
        "新增条件" => "Add Condition",
        "清空" => "Clear",
        "隐藏面板" => "Hide Panel",
        "清除排序" => "Clear Sort",
        "全选" => "Select All",
        "全不选" => "Deselect All",
        "替换" => "Replace",
        "替换▲" => "Replace ▲",
        "替换▼" => "Replace ▼",
        "查找…" => "Find...",
        "替换为…" => "Replace with...",
        "全部替换" => "Replace All",
        "正则错误: {}" => "Regex error: {}",
        "无" => "None",
        "到" => "to",
        "起始值" => "Start value",
        "结束值" => "End value",
        "输入值" => "Enter value",
        "输入前缀" => "Enter prefix",
        "输入后缀" => "Enter suffix",
        "输入匹配内容" => "Enter match content",
        "输入原始条件" => "Enter raw condition",
        "输入查询名称" => "Enter query name",
        "输入起始值" => "Enter start value",
        "选择列" => "Select Columns",
        "逗号分隔多个值" => "Comma-separated values",
        "包含" => "Contains",
        "不包含" => "Not Contains",
        "在列表" => "In List",
        "不在列表" => "Not In List",
        "介于" => "Between",
        "不介于" => "Not Between",
        "开始是" => "Starts With",
        "开始不是" => "Not Starts With",
        "结束是" => "Ends With",
        "结束不是" => "Not Ends With",
        "是空的" => "Is Empty",
        "不是空的" => "Is Not Empty",
        "使用正则表达式" => "Use Regex",
        "大小写敏感" => "Case Sensitive",
        "设置为空白字符串" => "Set to Empty String",
        "设置为空白字符串 ({})" => "Set to Empty String ({})",
        "未应用" => "Not Applied",
        "删除确认" => "Delete Confirmation",
        "确认要删除 {} 条记录吗？" => "Confirm delete {} record(s)?",
        "确认要删除「{}」吗？" => "Confirm delete \"{}\"?",
        "确认要删除「{}」吗？此操作不可撤销。" => "Confirm delete \"{}\"? This cannot be undone.",
        "确认要清空「{}」吗？此操作不可撤销。" => "Confirm clear \"{}\"? This cannot be undone.",
        "确认要清空 {} 个表吗？此操作不可撤销。" => "Confirm clear {} tables? This cannot be undone.",
        "确认要删除 {} 个表吗？此操作不可撤销。" => "Confirm delete {} tables? This cannot be undone.",
        "确认保存" => "Confirm Save",
        "即将执行 {} 条 SQL，修改 {} 个单元格：" => "About to execute {} SQL statement(s), modifying {} cell(s):",
        "已有" => "Existing",
        "首个" => "First",
        "第 {} 页" => "Page {}",
        "跳到首页" => "Go to First Page",
        "跳到第 {} 页" => "Go to Page {}",
        "已在第一页" => "Already on first page",
        "已在最后一页" => "Already on last page",
        "总页数未知，无法跳到最后一页" => "Total pages unknown, cannot jump to last page",
        "缩放: {}%" => "Zoom: {}%",
        "触发自动补全" => "Trigger Autocomplete",
        "▼ 降序" => "▼ Descending",
        "▲ 升序" => "▲ Ascending",
        "◉ 语句预览" => "◉ Statement Preview",
        "▶ 执行选中语句" => "▶ Execute Selected",
        "执行选中语句" => "Execute Selected",
        "执行选中语句 ({}+R)" => "Execute Selected ({}+R)",
        "▶ 执行当前语句" => "▶ Execute Current Statement",
        "✕ 取消编辑" => "✕ Cancel Edit",
        "● {} 处未保存的修改" => "● {} unsaved change(s)",
        "{} 条日志" => "{} log entries",
        "货币, 货币金额" => "MONEY, currency amount",
        "时间间隔, 时间差" => "INTERVAL, time difference",
        "时间戳, 日期时间" => "TIMESTAMP, datetime",
        "时间戳, 时间戳" => "TIMESTAMP",
        "枚举, 枚举值列表" => "ENUM, enumeration",
        "集合, 集合值列表" => "SET, value set",
        "数组, 整数数组" => "ARRAY, integer array",
        "数组, 文本数组" => "ARRAY, text array",
        "精确数值, 可指定精度" => "NUMERIC, exact precision",
        "文本, 无限长度" => "TEXT, unlimited length",
        "自增整数, 自动递增" => "SERIAL, auto-increment",
        "自增大整数, 自动递增" => "BIGSERIAL, auto-increment",
        "自增小整数, 自动递增" => "SMALLSERIAL, auto-increment",
        "带时区时间戳, 日期时间+时区" => "TIMESTAMPTZ, date+time with TZ",
        "带时区时间, 时间+时区" => "TIMETZ, time with TZ",
        "位串, 定长位字段" => "BIT, fixed-length bit string",
        "变长位串, 位字段" => "VARBIT, variable-length bit string",
        "全文检索向量, 已分词文本" => "TSVECTOR, search vector",
        "全文检索查询, 查询表达式" => "TSQUERY, search query",
        "几何点, 二维坐标" => "POINT, 2D coordinate",
        "二进制, 二进制大对象" => "BLOB, binary large object",
        "定长字符串, 可指定长度" => "CHAR, fixed length",
        "变长二进制, 0-65535 字节" => "VARBINARY, 0-65535 bytes",
        "定长二进制, 0-255 字节" => "BINARY, 0-255 bytes",
        "中二进制, 最大 16777215 字节" => "MEDIUMBLOB, max 16MB",
        "📋 复制" => "📋 Copy",
        "📋 复制字段名" => "📋 Copy Column Name",
        "[DEBUG] 加载连接树成功" => "[DEBUG] Connection tree loaded",
        "[DEBUG] 加载连接树失败" => "[DEBUG] Connection tree failed",
        "[DEBUG] 加载节点子级成功" => "[DEBUG] Node children loaded",
        "[DEBUG] 加载节点子级失败" => "[DEBUG] Node children failed",

        // ── 快捷键标签 ──
        "查找+替换" => "Find + Replace",
        "关闭标签页" => "Close Tab",
        "关闭所有标签页" => "Close All Tabs",
        "标签页后退" => "Tab Back",
        "标签页前进" => "Tab Forward",
        "最近打开的标签页" => "Recent Tabs",
        "暂无最近标签页" => "No recent tabs",
        "筛选历史" => "Filter History",
        "排序历史" => "Sort History",
        "暂无筛选历史" => "No filter history",
        "暂无排序历史" => "No sort history",
        "历史筛选/排序" => "Filter/Sort History",
        "刚刚" => "Just now",
        "{} 分钟前" => "{} min ago",
        "{} 小时前" => "{} hr ago",
        "{} 天前" => "{} day(s) ago",
        "执行查询" => "Execute Query",
        "执行光标所在语句" => "Execute Statement at Cursor",
        "限制 1000 行" => "Limit 1000 rows",
        "查看 DDL" => "View DDL",
        "在编辑器中打开" => "Open in Editor",
        "显示全部" => "Show All",
        "表名：查看 DDL" => "Table name: view DDL",
        "SQL 表名：打开表" => "SQL table name: open table",
        "解除默认 1000 行限制，按上次执行方式重跑" => "Remove the default 1000-row limit and rerun the last execution",
        "对没有 LIMIT 的 SELECT 自动追加 LIMIT 1000；取消勾选可查询全部" => "Append LIMIT 1000 to SELECTs without LIMIT; untick to run the full query",
        "仅查询" => "Query Only",
        "勾选后只允许执行查询语句（SELECT/SHOW/EXPLAIN 等），写操作会被拦截" => "When ticked, only query statements (SELECT/SHOW/EXPLAIN, etc.) can run; write operations are blocked",
        "「仅查询」模式下只能执行查询语句" => "Only query statements can run in \"Query Only\" mode",
        "未执行：`{}` 不是查询语句；需执行写操作请先取消工具栏「仅查询」" => "Not executed: `{}` is not a query statement; untick \"Query Only\" in the toolbar to run write operations",
        "已默认限制前 1000 行；可在工具栏取消「限制 1000 行」以查询全部" => "Limited to the first 1000 rows by default; untick \"Limit 1000 rows\" in the toolbar to run the full query",
        "输入以搜索…" => "Type to search…",
        "没有匹配项" => "No matches",
        "Explain 查询" => "Explain Query",
        "切换行注释" => "Toggle Line Comment",
        "切换注释" => "Toggle Comment",
        "自动补全" => "Autocomplete",
        "查找（编辑器/结果）" => "Find (Editor/Results)",
        "放大" => "Zoom In",
        "缩小" => "Zoom Out",
        "重置缩放" => "Reset Zoom",
        "自定义: {}" => "Custom: {}",
        "表" => "Table",
        "视图" => "View",

        // ── 生成数据 ──
        "生成数据" => "Generate Data",
        "正在生成测试数据..." => "Generating test data...",
        "已生成 {} 条测试数据" => "Generated {} rows of test data",
        "数据为随机测试数据" => "Data is random test data",
        "生成测试数据" => "Generate Test Data",
        "生成数量" => "Count",
        "开始生成" => "Start",
        "行" => "rows",
        "再次生成" => "Generate Again",
        "表定义未加载" => "Table definition not loaded",
        "列约束" => "Column Constraints",
        "清除全部" => "Clear All",
        "收起" => "Collapse",
        "范围" => "Range",
        "枚举" => "Enum",
        "正则" => "Regex",
        "最小值" => "Min",
        "最大值" => "Max",
        "值列表（逗号分隔）" => "Values (comma-separated)",
        "正则表达式" => "Regex Pattern",
        "测试" => "Test",
        "示例: {}" => "Example: {}",
        "范围: {} ~ {}" => "Range: {} ~ {}",
        "枚举: {}..." => "Enum: {}...",
        "枚举: {}" => "Enum: {}",
        "正则: {}" => "Regex: {}",
        "允许NULL值" => "Allow NULL",
        "使用默认值" => "Use Default",

        "重启完成更新" => "Restart to update",
        "重试" => "Retry",
        "下载任务异常终止" => "Download task terminated unexpectedly",
        "网络错误: {}" => "Network error: {}",
        "下载失败: HTTP {}" => "Download failed: HTTP {}",
        "无法创建临时文件: {}" => "Cannot create temp file: {}",
        "下载中断: {}" => "Download interrupted: {}",
        "挂载 DMG 失败: {}" => "Failed to mount DMG: {}",
        "挂载 DMG 失败" => "Failed to mount DMG",
        "无法备份旧版本: {}" => "Cannot backup old version: {}",
        "复制应用失败: {}" => "Failed to copy application: {}",
        "复制应用失败" => "Failed to copy application",
        "自动更新暂不支持此平台" => "Auto-update is not supported on this platform",

        "详细" => "Detail",
        "提示" => "Hint",
        "位置" => "Position",

        // ── AI 助手 ──
        "AI" => "AI",
        "AI 设置" => "AI Settings",
        "AI 助手" => "AI Assistant",
        "优化语句" => "Optimize Statement",
        "解释语句" => "Explain Statement",
        "✨ 优化当前语句（AI）" => "✨ Optimize Current Statement (AI)",
        "💡 解释当前语句（AI）" => "💡 Explain Current Statement (AI)",
        "选择文本" => "Select Text",
        "返回渲染视图" => "Back to Rendered View",
        "拖选或 ⌘A 全选后复制" => "Drag to select or ⌘A to select all, then copy",
        "插入编辑器" => "Insert into Editor",
        "数据质量检查" => "Data Quality Check",
        "数据分析" => "Data Analysis",
        "提供商" => "Provider",
        "模型" => "Model",
        "AI 设置..." => "AI Settings...",
        "AI 助手面板" => "AI Assistant Panel",
        "停止生成" => "Stop",
        "正在测试连接..." => "Testing connection...",
        "连接成功" => "Connection successful",
        "连接失败: {}" => "Connection failed: {}",
        "AI 配置已保存" => "AI settings saved",
        "已激活" => "Active",
        "继续提问… (/clear 清空)" => "Ask a follow-up... (/clear to reset)",
        "AI 正在回复..." => "AI is responding...",
        "{} 条对话" => "{} messages",
        "输入问题开始对话..." => "Type a question to start chatting...",
        "输入 /clear 清空对话" => "Type /clear to reset conversation",
        "请先执行查询后再使用数据检查/分析功能" => "Please execute a query before using data check/analysis",
        "模型列表" => "Model List",
        "已切换模型" => "Model switched",
        "默认模型" => "Default Model",
        "在侧边栏定位" => "Locate in sidebar",
        "查看 DDL 面板 ({}+2)" => "View DDL Panel ({}+2)",
        "整数, 有符号 64 位" => "INTEGER, signed 64-bit",
        "文本, 字符串" => "TEXT, string",
        "浮点数, 8 字节 IEEE" => "REAL, 8-byte IEEE float",
        "二进制, 原样存储" => "BLOB, stored as-is",
        "数值, 亲和性类型" => "NUMERIC, affinity type",

        // ── MongoDB 类型建议 ──
        "字符串, 文本数据" => "String, text data",
        "32位整数, -2^31 ~ 2^31-1" => "32-bit integer, -2^31 ~ 2^31-1",
        "64位整数, -2^63 ~ 2^63-1" => "64-bit integer, -2^63 ~ 2^63-1",
        "双精度浮点数, IEEE 754" => "Double, IEEE 754",
        "布尔, true/false" => "Boolean, true/false",
        "对象ID, 12字节唯一标识" => "ObjectID, 12-byte unique identifier",
        "日期时间, UTC 日期时间" => "Date, UTC datetime",
        "数组, 值的有序列表" => "Array, ordered list of values",
        "嵌入文档, 子文档" => "Embedded document, sub-document",
        "128位十进制, 精确数值" => "128-bit decimal, exact numeric value",
        "时间戳, MongoDB 内部时间戳" => "Timestamp, MongoDB internal timestamp",
        "正则表达式, 模式匹配" => "Regex, pattern matching",
        "JavaScript, JS 代码" => "JavaScript, JS code",
        "空值, null" => "Null, null",

        // ── 表结构编辑 ──
        "注释:" => "Comment:",
        "表注释:" => "Table comment:",
        "表注释" => "Table comment",
        "ON UPDATE" => "ON UPDATE",
        "更新时刷新" => "Refresh on update",

        // ── 结果表头 / 进程列表 ──
        "SQL" => "SQL",

        // ── 新增记录 ──
        "保存新增" => "Save New",
        "取消新增" => "Cancel New",

        // ── MongoDB 命令复制 ──
        "复制为 insertMany 命令" => "Copy as insertMany command",

        // ── 表数据视图 ──
        "正在加载字段..." => "Loading fields...",
        "加载失败" => "Load failed",

        // ── 通用按钮 ──
        "执行" => "Execute",
        "确认" => "Confirm",
        "自定义" => "Custom",

        // ── 连接测试 ──
        "连接失败" => "Connection failed",
        "连接测试失败: 后台任务异常终止" => "Connection test failed: background task terminated unexpectedly",

        // ── 配置文件导入 ──
        "配置文件中没有数据" => "No data found in the configuration file",

        // ── app.rs 新增 ──
        "{} (副本)" => "{} (copy)",
        "错误: {}" => "Error: {}",
        "任务执行失败: {}" => "Task execution failed: {}",
        "{}@{} 模式列表" => "{}@{} schemas",
        "{}@{} 集合信息" => "{}@{} collections",
        "{}@{} 表信息" => "{}@{} tables",
        "未知工具" => "Unknown tool",
        "模式名" => "Schema",
        "拥有者" => "Owner",
        "表数量" => "Table Count",
        "脚本" => "Script",
        "行索引越界" => "Row index out of bounds",

        // ── ai-service / slowlog-parser ──
        "工具调用超过最大轮次" => "Maximum tool call rounds exceeded",
        "解析错误: {}" => "Parse error: {}",
        "启动安装程序失败（UAC 提权被拒绝或取消）" => "Failed to launch installer (UAC elevation denied or cancelled)",
        "保存排序失败: {}" => "Failed to save sort: {}",
        "展开全部" => "Expand All",
        "收起全部" => "Collapse All",
        "定位当前查询" => "Locate current query",
        "（节点）" => " (node)",
        "已移动保存查询" => "Saved query moved",
        "移动查询失败: {}" => "Failed to move query: {}",

        // ── 审查修复补充 ──
        "AI 服务错误: {}" => "AI service error: {}",
        "API Key 无效或权限不足" => "Invalid API key or insufficient permissions",
        "请求频率超限，请稍后重试" => "Rate limit exceeded, please retry later",
        "响应解析失败: {}" => "Failed to parse response: {}",
        "切换 DDL 面板" => "Toggle DDL panel",
        "保存失败: {}" => "Save failed: {}",
        "正在保存修改..." => "Saving changes...",
        "加载中" => "Loading",
        "片段" => "Snippet",
        "缺少文档参数" => "Missing document argument",
        "参数解析失败: {}" => "Failed to parse argument: {}",
        " - 副本" => " - copy",
        " - 副本 ({})" => " - copy ({})",
        "慢日志文件超过 {} MB，请先切分后再分析" => "Slow log is larger than {} MB; split it before analyzing",

        // ── P0/P1 修复新增 ──
        "SSE 数据流缓冲区超过 8 MiB 上限，连接可能异常" => "SSE buffer exceeded the 8 MiB limit; the connection may be abnormal",
        "{} 需要过滤条件参数；如需匹配全部记录请显式传入 {}" => "{} requires a filter argument; pass {} explicitly to match all records",
        "主密钥文件损坏（应为 32 字节）：{}。删除该文件后需重新输入所有已保存的密码" => "Master key file is corrupted (expected 32 bytes): {}. Delete it and re-enter all saved passwords",
        "前一条语句失败，本条未执行" => "Previous statement failed; this one was not executed",
        "加密失败" => "Encryption failed",
        "密文校验失败（可能被篡改，或主密钥不匹配）" => "Ciphertext verification failed (tampered or wrong master key)",
        "导入成功：新增 {} 个连接，{} 条查询，{} 条查询因缺少归属连接被跳过" => "Imported {} connections and {} queries; {} queries skipped because their connection was missing",
        "无法创建临时文件 {}: {}" => "Failed to create temporary file {}: {}",
        "有未保存的修改，请先保存后再刷新、排序或翻页" => "There are unsaved changes; save them before refreshing, sorting, or paging",
        "当前连接绑定数据库 {}，不能操作数据库 {}" => "This connection is bound to database {} and cannot operate on database {}",
        "有未保存的修改，请先保存或取消后再排序" => "There are unsaved changes; save or cancel them before sorting",
        "有未保存的修改，请先保存或取消后再切换结果" => "There are unsaved changes; save or cancel them before switching results",
        "有未保存的修改，请先保存或取消后再关闭结果" => "There are unsaved changes; save or cancel them before closing the result",
        "有未保存的修改，请先保存或取消后再执行" => "There are unsaved changes; save or cancel them before running",
        "该表没有主键，无法安全定位行，已禁止保存" => "This table has no primary key; saving row changes is disabled",
        "语句未影响任何行，记录可能已被修改或删除" => "The statement affected 0 rows; the record may have been changed or deleted",
        "SQLite 不支持修改主键或自增属性，请重建表" => "SQLite cannot alter primary keys or auto-increment; rebuild the table instead",
        "createIndex 需要索引键参数" => "createIndex requires an index key argument",
        "该命令不支持 .limit()/.skip()/.sort()/.project()/.maxTimeMS() 链式调用" => "This command does not support .limit()/.skip()/.sort()/.project()/.maxTimeMS() chaining",
        "文件尚未成功保存，已取消关闭" => "The file was not saved successfully; closing has been cancelled",
        "等待空闲连接超时（30 秒），请检查是否有长时间未完成的查询" => "Timed out waiting for an idle connection (30s); check for long-running queries",
        "网络流意外中断，回答可能不完整" => "Network stream ended unexpectedly; the answer may be incomplete",
        "该标签页已有语句正在执行" => "A statement is already running in this tab",
        "该连接没有可用的密码：请在连接设置中保存密码，或重新输入密码" => "No password available for this connection: save or re-enter it in connection settings",
        "配置文件中存在不支持的数据库类型: {}" => "Unsupported database type in config file: {}",
        "配置文件中的端口不是合法数字: {}" => "Invalid port in config file: {}",

        "未加载到表，请在侧边栏刷新连接" => "No table loaded; refresh the connection in the sidebar",
        "正在加载表..." => "Loading table...",

        "获取校验和失败: {}" => "Failed to fetch checksum: {}",
        "读取校验和失败: {}" => "Failed to read checksum: {}",
        "校验和格式非法，已放弃安装" => "Invalid checksum format; installation aborted",
        "读取更新包失败: {}" => "Failed to read update package: {}",
        "校验任务失败: {}" => "Checksum verification failed: {}",
        "更新包校验失败：文件可能被篡改，已删除下载内容" => "Update package checksum mismatch: the file may have been tampered with; download deleted",

        "刷新元数据缓存" => "Refresh Metadata Cache",
        "已清空元数据缓存，正在重新加载..." => "Metadata cache cleared; reloading...",

        "正在转储" => "Dumping",
        "正在收集表清单…" => "Collecting table list…",
        "正在转储第 {} / {} 张表" => "Dumping table {} of {}",
        "共 {} 张表" => "{} tables in total",
        "已写入 {}" => "Written {}",
        "已用时 {} 秒" => "{} s elapsed",
        "取消会在当前表处理完后生效" => "Cancellation takes effect after the current table finishes",
        "取消转储" => "Cancel dump",
        "正在取消转储…" => "Cancelling dump…",
        "已取消转储" => "Dump cancelled",
        "已有转储任务正在进行" => "A dump is already in progress",
        "转储已取消" => "Dump cancelled",

        // ── 国际化审查补充 ──
        "你" => "You",
        "禁用" => "Disable",
        "优先" => "Prefer",
        "必须" => "Require",
        "服务地址" => "Base URL",
        "API 密钥" => "API Key",
        "未知" => "Unknown",
        "在 {} 上" => "on {}",
        "使用 {}" => "using {}",
        "代价" => "Cost",
        "宽度" => "Width",
        "模式" => "Schema",
        "Mongo" => "Mongo",
        "受影响行数" => "Affected rows",

        // ── AI 提示词 ──
        "你是一个数据库专家助手。当前使用的数据库是 {}。\n以下是相关表/集合的结构信息：\n{}\n\n请用中文回复。回答要简洁专业。" => "You are a database expert assistant. The current database is {}.\nHere is the schema of the relevant tables/collections:\n{}\n\nPlease reply in English. Keep your answers concise and professional.",
        "请评估以下数据库查询语句，不要无条件重写。\n - 如果它已经足够简洁合理（没有可避免的全表扫描、索引失效、多余子查询等问题），直接回答「无需优化」，用一两句话说明理由即可，不要为了凑数编造优化建议。\n - 只有确实存在可改进之处时，才给出优化后的语句，并说明优化原因和预期效果。\n\n当前语句：\n{}" => "Evaluate the following database query statement; do not rewrite it unconditionally.\n - If it is already concise and reasonable (no avoidable full table scans, invalid indexes, redundant subqueries, etc.), reply with \"No optimization needed\" and briefly explain why; do not invent suggestions just to fill space.\n - Only when there is a real improvement, provide the optimized statement and explain the reason and expected effect.\n\nCurrent statement:\n{}",
        "请解释以下数据库查询语句的含义，用通俗易懂的语言说明：\n1. 这条语句做了什么\n2. 查询了哪些表/集合\n3. 关键条件和逻辑\n\n语句：\n{}" => "Explain the following database query statement in plain language:\n1. What this statement does\n2. Which tables/collections are queried\n3. Key conditions and logic\n\nStatement:\n{}",
        "请检查以下数据的质量问题，包括但不限于：\n- 空值/NULL 比例\n- 重复数据\n- 异常值\n- 数据类型不一致\n- 格式问题\n\n查询语句：{}\n数据（前 {} 行）：\n{}" => "Check the following data for quality issues, including but not limited to:\n- Null/NULL ratio\n- Duplicate data\n- Outliers\n- Inconsistent data types\n- Format issues\n\nQuery:\n{}\nData (first {} rows):\n{}",
        "请对以下数据进行分析，提供：\n1. 数据概览（行数、列数）\n2. 各列的统计特征\n3. 关键发现和趋势\n4. 潜在的业务洞察\n\n查询语句：{}\n数据（前 {} 行）：\n{}" => "Analyze the following data and provide:\n1. Data overview (row count, column count)\n2. Statistical characteristics of each column\n3. Key findings and trends\n4. Potential business insights\n\nQuery:\n{}\nData (first {} rows):\n{}",
        "请回复\"连接成功\"两个字。" => "Please reply with exactly \"Connection successful\".",

        // ── AI 工具描述 ──
        "\n…（工具结果过长，已截断）" => "\n… (tool result too long; truncated)",
        "列出当前连接中的所有数据库" => "List all databases in the current connection",
        "列出指定数据库下的所有 schema（模式）" => "List all schemas in the specified database",
        "列出指定数据库/schema 下的表和视图，默认最多返回 200 个，可用 offset 翻页" => "List tables and views in the specified database/schema; returns up to 200 by default and supports offset paging",
        "数据库名称（可选）" => "Database name (optional)",
        "schema 名称（可选，MySQL 无需传）" => "Schema name (optional; not required for MySQL)",
        "跳过前 N 个表（默认 0）" => "Skip the first N tables (default 0)",
        "最多返回数量（默认 200，最大 1000）" => "Maximum number to return (default 200, max 1000)",
        "获取指定表的列定义（表名可为短表名或 schema.table），包括列名、数据类型、是否主键、注释等" => "Get column definitions of the specified table (table name may be a short name or schema.table), including column names, data types, primary key flags, comments, etc.",
        "schema 名称（可选）" => "Schema name (optional)",
        "按关键词搜索表名和列名，最多返回 50 条" => "Search table and column names by keyword; returns up to 50 results",
        "搜索关键词" => "Search keyword",

        // ── 核心错误与驱动校验 ──
        "校验错误: {}" => "Validation error: {}",
        "连接错误: {}" => "Connection error: {}",
        "查询错误: {}" => "Query error: {}",
        "存储错误: {}" => "Storage error: {}",
        "不支持的功能: {}" => "Unsupported feature: {}",
        "未找到: {}" => "Not found: {}",
        "缺少数据库" => "Missing database",
        "缺少 schema" => "Missing schema",
        "连接句柄类型不匹配（需要 PostgreSQL）" => "Unexpected connection handle (expected PostgreSQL)",
        "连接句柄类型不匹配（需要 MySQL）" => "Unexpected connection handle (expected MySQL)",
        "连接句柄类型不匹配（需要 SQLite）" => "Unexpected connection handle (expected SQLite)",
        "连接句柄类型不匹配（需要 MongoDB）" => "Unexpected connection handle (expected MongoDB)",
        "MySQL 表操作需要指定数据库" => "MySQL table operations require a database",
        "MySQL 存储过程操作需要指定数据库" => "MySQL routine operations require a database",
        "distinct 需要指定字段名" => "distinct requires a field name",
        "不支持的链式方法: {}" => "Unsupported chained method: {}",

        "MongoDB 会在创建集合时自动创建数据库，无法单独创建空数据库" => "MongoDB creates databases automatically when a collection is created; an empty database cannot be created separately",

        // ── 连接能力：SSH/代理/TLS ──
        "CA 证书路径" => "CA Certificate Path",
        "客户端证书路径" => "Client Certificate Path",
        "客户端私钥路径" => "Client Private Key Path",
        "验证 CA" => "Verify CA",
        "完全验证" => "Verify Full",
        "认证数据库" => "Authentication Database",
        "读取偏好" => "Read Preference",
        "使用 SSH 隧道" => "Use SSH Tunnel",
        "SSH 主机" => "SSH Host",
        "SSH 端口" => "SSH Port",
        "SSH 用户名" => "SSH Username",
        "SSH 认证方式" => "SSH Authentication",
        "SSH 密码" => "SSH Password",
        "私钥" => "Private Key",
        "私钥文件" => "Private Key File",
        "私钥密码" => "Private Key Passphrase",
        "SSH Agent" => "SSH Agent",
        "使用 SSH_AUTH_SOCK / Pageant 中的密钥" => "Use keys from SSH_AUTH_SOCK / Pageant",
        "使用代理" => "Use Proxy",
        "代理类型" => "Proxy Type",
        "代理主机" => "Proxy Host",
        "代理端口" => "Proxy Port",
        "代理用户名" => "Proxy Username",
        "代理密码" => "Proxy Password",
        "SSH 隧道优先于代理" => "SSH tunnel takes precedence over the proxy",
        "SSH 连接失败: {}" => "SSH connection failed: {}",
        "SSH 认证失败: {}" => "SSH authentication failed: {}",
        "SSH 认证失败" => "SSH authentication failed",
        "SSH 私钥加载失败: {}" => "Failed to load SSH private key: {}",
        "SSH Agent 连接失败: {}" => "Failed to connect to SSH agent: {}",
        "SSH 隧道监听失败: {}" => "Failed to start SSH tunnel listener: {}",
        "当前平台不支持 SSH Agent" => "SSH agent is not supported on this platform",
        "代理监听失败: {}" => "Failed to start proxy listener: {}",
        "代理连接失败: {}" => "Proxy connection failed: {}",
        "代理 CONNECT 握手失败" => "Proxy CONNECT handshake failed",
        "SOCKS5 代理握手失败" => "SOCKS5 proxy handshake failed",
        "SOCKS5 代理认证信息过长" => "SOCKS5 proxy credentials are too long",
        "SOCKS5 代理认证失败" => "SOCKS5 proxy authentication failed",
        "SOCKS5 目标主机名过长" => "SOCKS5 target hostname is too long",
        "SSL 已禁用" => "SSL is disabled",
        "TLS 初始化失败: {}" => "TLS initialization failed: {}",
        "读取 CA 证书失败: {}" => "Failed to read CA certificate: {}",
        "解析 CA 证书失败: {}" => "Failed to parse CA certificate: {}",
        "读取 TLS 客户端证书失败: {}" => "Failed to read TLS client certificate: {}",
        "读取 TLS 客户端私钥失败: {}" => "Failed to read TLS client private key: {}",
        "加载客户端证书失败: {}" => "Failed to load client certificate: {}",
        "MongoDB 经 SSH/代理连接时无法覆盖 TLS 主机名校验，请关闭隧道/代理或把 TLS 模式设为“必须”" => "TLS hostname verification cannot be overridden when MongoDB is accessed through an SSH tunnel or proxy; disable the tunnel/proxy or set the TLS mode to Require",

        "MySQL 客户端证书需要同时提供 PEM 证书和私钥路径" => "MySQL client certificates require both PEM certificate and private key paths",
        "当前 MySQL TLS 实现不支持加密的客户端私钥，请使用未加密 PEM 私钥" => "The current MySQL TLS implementation does not support encrypted client keys; use an unencrypted PEM private key",
        "当前 PostgreSQL TLS 实现不支持加密的客户端私钥，请使用未加密 PEM 私钥" => "The current PostgreSQL TLS implementation does not support encrypted client keys; use an unencrypted PEM private key",

        "客户端证书/私钥（PEM）" => "Client Certificate/Key (PEM)",
        "SSH 主机不能为空" => "SSH host cannot be empty",
        "SSH 用户名不能为空" => "SSH username cannot be empty",
        "SSH 私钥文件不能为空" => "SSH private key file cannot be empty",
        "代理主机不能为空" => "Proxy host cannot be empty",
        "代理端口必须大于 0" => "Proxy port must be greater than 0",

        "基础配置" => "Basic",
        "高级配置" => "Advanced",
        "SQLite 为本地文件数据库，无需高级网络配置" => "SQLite is a local file database and does not need advanced network settings",

        "SSH 隧道" => "SSH Tunnel",
        "代理" => "Proxy",
        "勾选后通过 SSH 跳板机连接数据库" => "Connect to the database through an SSH bastion host",
        "勾选后通过 SOCKS5 / HTTP 代理连接数据库" => "Connect to the database through a SOCKS5 / HTTP proxy",

        "PostgreSQL 客户端证书需要同时提供 PEM 证书和私钥路径" => "PostgreSQL client certificates require both PEM certificate and private key paths",
        "集合名称" => "Collection Name",
        "MongoDB 创建数据库需要指定集合名称" => "Creating a MongoDB database requires a collection name",

        "不支持的导出密码密文格式" => "Unsupported export password ciphertext format",
        "导出密码不能为空" => "Export password cannot be empty",
        "导出密码密文已损坏" => "Export password ciphertext is corrupted",
        "导出文件中的密码数据格式错误" => "Invalid password data in export file",
        "已导出配置到 {}（密码已加密）" => "Configuration exported to {} (passwords encrypted)",
        "无法解密导出文件中的密码，请检查导出密码" => "Cannot decrypt passwords in export file; check the export password",
        "设置导出密码，用于加密连接口令（至少 1 位）" => "Set an export password to encrypt connection secrets (at least 1 character)",
        "输入导出时设置的密码（文件未加密可留空）" => "Enter the password set during export (leave empty for unencrypted files)",

        _ => key,
    }
}

#[cfg(test)]
mod coverage_tests {
    use regex::Regex;
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};

    fn unescape(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        let chars: Vec<char> = raw.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '\\' && i + 1 < chars.len() {
                match chars[i + 1] {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    '0' => out.push('\0'),
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    'u' if chars.get(i + 2) == Some(&'{') => {
                        if let Some(end) = chars[i + 3..].iter().position(|c| *c == '}') {
                            let hex: String = chars[i + 3..i + 3 + end].iter().collect();
                            if let Ok(code) = u32::from_str_radix(&hex, 16)
                                && let Some(ch) = char::from_u32(code)
                            {
                                out.push(ch);
                            }
                            i = i + 3 + end + 1;
                            continue;
                        }
                        out.push(chars[i + 1]);
                    }
                    other => out.push(other),
                }
                i += 2;
            } else {
                out.push(chars[i]);
                i += 1;
            }
        }
        out
    }

    fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if matches!(name, "target" | "third_party" | ".git") {
                    continue;
                }
                collect_rust_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    /// 翻译表与源码必须严格一一对应：
    /// - 代码里出现的每个 `tr!` 字面量都要有英文翻译；
    /// - 翻译表里不允许残留没人使用的 key（防止文案改动后静默腐化）。
    #[test]
    fn translation_table_matches_source_usage() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace = manifest.parent().and_then(|p| p.parent()).expect("workspace root");
        let mut files = Vec::new();
        for sub in ["apps", "crates"] {
            collect_rust_files(&workspace.join(sub), &mut files);
        }

        let tr_re = Regex::new(r#"tr!\(\s*"((?:[^"\\]|\\.)*)""#).expect("tr! regex");
        let arm_re =
            Regex::new(r#"(?m)^\s*"((?:[^"\\]|\\.)*)"\s*=>"#).expect("en() arm regex");

        let mut used: HashSet<String> = HashSet::new();
        for path in &files {
            if path.ends_with("crates/i18n/src/lib.rs") {
                continue;
            }
            let text = match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(_) => continue,
            };
            for captures in tr_re.captures_iter(&text) {
                used.insert(unescape(&captures[1]));
            }
        }

        let source = std::fs::read_to_string(manifest.join("src/lib.rs")).expect("read lib.rs");
        // 只扫描 en() 的函数体：从 `fn en(` 到第一个 4 空格缩进的 `}`。
        // （翻译文案里含 `{}` 占位符，不能靠数大括号定位。）
        let mut body = String::new();
        let mut in_en = false;
        for line in source.lines() {
            if line.starts_with("fn en(") {
                in_en = true;
                continue;
            }
            if in_en && line == "    }" {
                break;
            }
            if in_en {
                body.push_str(line);
                body.push('\n');
            }
        }
        assert!(!body.is_empty(), "未能定位 en() 函数体");
        let defined: HashSet<String> = arm_re
            .captures_iter(&body)
            .map(|captures| unescape(&captures[1]))
            .collect();

        let mut missing: Vec<&String> = used.difference(&defined).collect();
        missing.sort();
        assert!(
            missing.is_empty(),
            "以下文案缺少英文翻译，请补到 en(): {missing:?}"
        );

        let mut unused: Vec<&String> = defined.difference(&used).collect();
        unused.sort();
        assert!(
            unused.is_empty(),
            "以下英文翻译没有任何 tr! 使用，请删除或补上使用点: {unused:?}"
        );
    }
}
