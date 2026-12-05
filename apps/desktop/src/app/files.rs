//! 右侧文件面板：目录扫描、打开/保存文件、复制粘贴删除、自动保存与冲突处理。
//!
//! 从 app/mod.rs 拆出；通过 `use super::*` 访问 DesktopApp 的状态与私有方法。

use super::*;
use super::style::*;
use i18n::tr;

impl DesktopApp {
pub(super) fn files_dir_key(dir: &std::path::Path) -> String {
        dir.to_string_lossy().to_string()
    }

    /// 侧边栏当前选中的连接/库，作为首次打开文件时的默认绑定。
    pub(super) fn sidebar_file_binding(&self) -> FileBinding {
        if let Some(node) = self.selected_sidebar_node() {
            let database = match node.node_type {
                ExplorerNodeType::Database | ExplorerNodeType::Schema => {
                    node.database.clone().or_else(|| Some(node.name.clone()))
                }
                _ => node.database.clone(),
            };
            return FileBinding {
                connection_id: Some(node.connection_id.clone()),
                database,
            };
        }
        FileBinding {
            connection_id: self.selected_connection.clone(),
            database: None,
        }
    }

    /// 扫描一个目录：只保留子目录与 *.sql，目录在前、各自按名称排序。
    pub(super) fn files_read_dir(dir: &std::path::Path) -> Vec<FilePanelEntry> {
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(metadata) = entry.metadata() else { continue };
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                if metadata.is_dir() {
                    dirs.push(FilePanelEntry { path, name, is_dir: true });
                } else if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("sql")) {
                    files.push(FilePanelEntry { path, name, is_dir: false });
                }
            }
        }
        dirs.sort_by_key(|entry| entry.name.to_lowercase());
        files.sort_by_key(|entry| entry.name.to_lowercase());
        dirs.extend(files);
        dirs
    }

pub(super) fn files_refresh_dir(&mut self, dir: &std::path::Path) {
        let entries = Self::files_read_dir(dir);
        self.files_dir_children.insert(Self::files_dir_key(dir), entries);
    }

    /// 后台刷新项目根与所有已展开目录（窗口重新获得焦点时调用）。
    pub(super) fn files_refresh_open_dirs_async(&mut self) {
        let Some(root) = self.files_root.clone() else { return };
        let mut dirs: Vec<std::path::PathBuf> = vec![root];
        dirs.extend(self.files_expanded.iter().map(std::path::PathBuf::from));
        let handle = self.runtime.handle().clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_files_scan = Some(receiver);
        handle.spawn_blocking(move || {
            let mut entries = Vec::new();
            let mut existing = std::collections::HashSet::new();
            for dir in dirs {
                let key = Self::files_dir_key(&dir);
                let children = Self::files_read_dir(&dir);
                // 目录消失时不保留缓存，并让调用方把它移出展开集合
                if dir.exists() {
                    existing.insert(key.clone());
                    entries.push((key, children));
                }
            }
            let _ = sender.send(FilesScanResult { entries, existing });
        });
    }

    /// 轮询后台目录扫描结果。
    pub(super) fn poll_files_scan(&mut self) {
        let Some(receiver) = self.pending_files_scan.take() else {
            return;
        };
        match receiver.try_recv() {
            Ok(result) => {
                for (key, entries) in result.entries {
                    self.files_dir_children.insert(key, entries);
                }
                self.files_expanded.retain(|key| result.existing.contains(key));
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.pending_files_scan = Some(receiver);
            }
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
    }

    /// 刷新项目根与所有已展开目录（同步版，供用户主动点击刷新时使用）。
    pub(super) fn files_refresh_open_dirs(&mut self) {
        let Some(root) = self.files_root.clone() else { return };
        self.files_refresh_dir(&root);
        let expanded: Vec<std::path::PathBuf> =
            self.files_expanded.iter().map(std::path::PathBuf::from).collect();
        for dir in expanded {
            if dir.is_dir() {
                self.files_refresh_dir(&dir);
            }
        }
        // 消失的目录移出展开集合，避免下次刷新反复失败
        self.files_expanded.retain(|key| std::path::Path::new(key).is_dir());
    }

pub(super) fn files_set_root(&mut self, dir: std::path::PathBuf) {
        self.files_root = Some(dir.clone());
        self.files_selected = None;
        self.files_expanded.clear();
        self.files_dir_children.clear();
        self.files_refresh_dir(&dir);
        let _ = self.services.save_ui_state("files_root", &dir.to_string_lossy());
    }

pub(super) fn files_pick_root(&mut self) {
        let mut dialog = FileDialog::new();
        if let Some(root) = &self.files_root {
            dialog = dialog.set_directory(root);
        }
        if let Some(dir) = dialog.pick_folder() {
            self.files_set_root(dir);
        }
    }

pub(super) fn files_toggle_dir(&mut self, dir: &std::path::Path) {
        let key = Self::files_dir_key(dir);
        if self.files_expanded.contains(&key) {
            self.files_expanded.remove(&key);
        } else {
            self.files_expanded.insert(key.clone());
            if !self.files_dir_children.contains_key(&key) {
                self.files_refresh_dir(dir);
            }
        }
    }

    /// 把目录树按展开状态摊平成行，供列表渲染。
    pub(super) fn files_collect_rows(
        &self,
        dir: &std::path::Path,
        depth: usize,
        rows: &mut Vec<FilePanelRow>,
    ) {
        if depth > 16 || rows.len() > 4000 {
            return;
        }
        let Some(children) = self.files_dir_children.get(&Self::files_dir_key(dir)) else {
            return;
        };
        for entry in children {
            let expanded = entry.is_dir
                && self.files_expanded.contains(&Self::files_dir_key(&entry.path));
            rows.push(FilePanelRow {
                path: entry.path.clone(),
                name: entry.name.clone(),
                is_dir: entry.is_dir,
                depth,
                expanded,
            });
            if expanded {
                self.files_collect_rows(&entry.path, depth + 1, rows);
            }
        }
    }

    /// 双击文件：已打开则切换过去，否则新建文件标签页。
    pub(super) fn files_open_file(&mut self, path: &std::path::Path) {
        if let Some(index) = self.tabs.iter().position(|tab| {
            matches!(tab, WorkspaceTab::Query(query) if query.file_path.as_deref() == Some(path))
        }) {
            self.active_tab = index;
            self.record_recent_tab();
            return;
        }
        let raw = match std::fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) => {
                self.status_level = StatusLevel::Error;
                self.status_message = tr!("无法读取文件 {}: {}", path.display(), error).into();
                return;
            }
        };
        // 容忍 UTF-8 BOM，避免 BOM 被当作脚本文本执行
        let content = raw.strip_prefix('\u{feff}').unwrap_or(&raw).to_string();
        let key = Self::files_dir_key(path);
        let binding = self
            .file_bindings
            .get(&key)
            .cloned()
            .unwrap_or_else(|| self.sidebar_file_binding());
        let title = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| tr!("查询").to_string());
        let mut tab = self.new_query_tab_state(
            binding.connection_id.clone(),
            binding.database.clone(),
            Some(content.clone()),
        );
        tab.title = title;
        tab.file_path = Some(path.to_path_buf());
        tab.file_saved_text = Some(content);
        tab.file_disk_mtime = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
        self.file_bindings.insert(key, binding);
        self.persist_file_bindings();
        self.tabs.push(WorkspaceTab::Query(tab));
        self.active_tab = self.tabs.len().saturating_sub(1);
        self.scroll_tabs_to_end = true;
    }

    /// 右键菜单的目标目录：选中目录则用它，选中文件则用其父目录。
    pub(super) fn files_target_dir(&self, entry: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
        match entry {
            Some(path) if path.is_dir() => Some(path.to_path_buf()),
            Some(path) => path.parent().map(|parent| parent.to_path_buf()),
            None => match self.files_selected.as_deref() {
                Some(path) if path.is_dir() => Some(path.to_path_buf()),
                Some(path) => path.parent().map(|parent| parent.to_path_buf()),
                None => self.files_root.clone(),
            },
        }
    }

pub(super) fn files_begin_new_entry(&mut self, parent: Option<std::path::PathBuf>, is_dir: bool) {
        let Some(parent) = parent else { return };
        self.files_expand_ancestors(&parent);
        self.files_entry_dialog = Some(FilesEntryDialog {
            kind: if is_dir {
                FilesEntryDialogKind::NewFolder { parent }
            } else {
                FilesEntryDialogKind::NewFile { parent }
            },
            // 默认留空，直接输入即可，省去删除占位字符串
            name: String::new(),
            error: None,
            focus_requested: false,
        });
    }

pub(super) fn files_begin_rename(&mut self, path: &std::path::Path) {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        self.files_entry_dialog = Some(FilesEntryDialog {
            kind: FilesEntryDialogKind::Rename {
                path: path.to_path_buf(),
            },
            name,
            error: None,
            focus_requested: false,
        });
    }

pub(super) fn files_validate_name(name: &str) -> Result<String, &'static str> {
        let name = name.trim();
        if name.is_empty() {
            return Err(tr!("名称不能为空"));
        }
        if name.contains('/') || name.contains('\\') {
            return Err(tr!("名称不能包含路径分隔符"));
        }
        if name == "." || name == ".." {
            return Err(tr!("名称无效"));
        }
        Ok(name.to_string())
    }

    /// 确认新建 / 重命名对话框：完成磁盘操作并刷新面板。
    pub(super) fn files_apply_entry_dialog(&mut self) {
        let Some(dialog) = self.files_entry_dialog.clone() else { return };
        let name = match Self::files_validate_name(&dialog.name) {
            Ok(name) => name,
            Err(error) => {
                if let Some(current) = self.files_entry_dialog.as_mut() {
                    current.error = Some(error.to_string());
                }
                return;
            }
        };
        // 新建文件时自动补 .sql 后缀，保证创建后能在文件面板中看到
        let name = if matches!(&dialog.kind, FilesEntryDialogKind::NewFile { .. })
            && std::path::Path::new(&name).extension().is_none()
        {
            format!("{name}.sql")
        } else {
            name
        };
        let result: Result<std::path::PathBuf, String> = match &dialog.kind {
            FilesEntryDialogKind::NewFolder { parent } => {
                let path = parent.join(&name);
                if path.exists() {
                    Err(tr!("已存在同名项").to_string())
                } else {
                    std::fs::create_dir_all(&path)
                        .map(|_| path)
                        .map_err(|error| error.to_string())
                }
            }
            FilesEntryDialogKind::NewFile { parent } => {
                let path = parent.join(&name);
                if path.exists() {
                    Err(tr!("已存在同名项").to_string())
                } else {
                    std::fs::write(&path, b"")
                        .map(|_| path)
                        .map_err(|error| error.to_string())
                }
            }
            FilesEntryDialogKind::Rename { path } => {
                let target = path
                    .parent()
                    .map(|parent| parent.join(&name))
                    .unwrap_or_else(|| path.with_file_name(&name));
                if target == *path {
                    Ok(target)
                } else if target.exists() {
                    Err(tr!("已存在同名项").to_string())
                } else {
                    std::fs::rename(path, &target)
                        .map(|_| target)
                        .map_err(|error| error.to_string())
                }
            }
        };
        match result {
            Ok(path) => {
                self.files_entry_dialog = None;
                if let FilesEntryDialogKind::Rename { path: old_path } = &dialog.kind {
                    self.files_rebase_paths(old_path, &path);
                }
                if let Some(parent) = path.parent() {
                    self.files_refresh_dir(parent);
                    self.files_expand_ancestors(parent);
                }
                // 目录改名后需要重新扫描它自身，否则子项缓存仍挂在旧路径上
                if path.is_dir() {
                    self.files_refresh_dir(&path);
                }
                self.files_selected = Some(path.clone());
                if matches!(&dialog.kind, FilesEntryDialogKind::NewFile { .. }) {
                    self.files_open_file(&path);
                }
                self.status_level = StatusLevel::Success;
                self.status_message = match &dialog.kind {
                    FilesEntryDialogKind::Rename { .. } => tr!("已重命名为 {}", name),
                    FilesEntryDialogKind::NewFolder { .. } => tr!("已新建文件夹 {}", name),
                    FilesEntryDialogKind::NewFile { .. } => tr!("已新建文件 {}", name),
                }
                .into();
            }
            Err(error) => {
                if let Some(current) = self.files_entry_dialog.as_mut() {
                    current.error = Some(error);
                }
            }
        }
    }

    /// 重命名目录后同步更新打开的标签页、文件绑定、展开状态与选中项。
    pub(super) fn files_rebase_paths(&mut self, old: &std::path::Path, new: &std::path::Path) {
        let rebase = |path: &std::path::Path| -> Option<std::path::PathBuf> {
            path.strip_prefix(old).ok().map(|rest| new.join(rest))
        };
        for workspace_tab in self.tabs.iter_mut() {
            let WorkspaceTab::Query(tab) = workspace_tab else { continue };
            let Some(path) = tab.file_path.clone() else { continue };
            let Some(rebased) = rebase(&path) else { continue };
            tab.title = rebased
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| tr!("查询").to_string());
            tab.file_path = Some(rebased);
        }
        let mut rebased_bindings: HashMap<String, FileBinding> = HashMap::new();
        for (key, binding) in std::mem::take(&mut self.file_bindings) {
            match rebase(std::path::Path::new(&key)) {
                Some(rebased) => {
                    rebased_bindings.insert(Self::files_dir_key(&rebased), binding);
                }
                None => {
                    rebased_bindings.insert(key, binding);
                }
            }
        }
        self.file_bindings = rebased_bindings;
        self.persist_file_bindings();

        let expanded: Vec<String> = self.files_expanded.iter().cloned().collect();
        for key in expanded {
            if let Some(rebased) = rebase(std::path::Path::new(&key)) {
                self.files_expanded.remove(&key);
                self.files_expanded.insert(Self::files_dir_key(&rebased));
                self.files_dir_children.remove(&key);
            }
        }
        if let Some(selected) = self.files_selected.clone() {
            if let Some(rebased) = rebase(&selected) {
                self.files_selected = Some(rebased);
            }
        }
    }

    /// 展开 dir 及其所有祖先目录，保证目录树能看到该路径。
    pub(super) fn files_expand_ancestors(&mut self, dir: &std::path::Path) {
        let Some(root) = self.files_root.clone() else { return };
        let mut current = dir.to_path_buf();
        while current.starts_with(&root) && current != root {
            let key = Self::files_dir_key(&current);
            if !self.files_dir_children.contains_key(&key) {
                self.files_refresh_dir(&current);
            }
            self.files_expanded.insert(key);
            let Some(parent) = current.parent().map(|parent| parent.to_path_buf()) else { break };
            current = parent;
        }
    }

pub(super) fn files_copy(&mut self, path: &std::path::Path) {
        self.files_clipboard = vec![path.to_path_buf()];
        self.status_level = StatusLevel::Success;
        self.status_message = tr!("已复制 {}", path.display()).into();
    }

pub(super) fn files_paste(&mut self, target_dir: Option<std::path::PathBuf>) {
        let Some(dir) = target_dir else { return };
        if self.files_clipboard.is_empty() {
            return;
        }
        let mut pasted: Vec<std::path::PathBuf> = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        for source in self.files_clipboard.clone() {
            let Some(name) = source
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
            else {
                continue;
            };
            let destination = unique_dest_path(&dir, &name);
            let result = if source.is_dir() {
                copy_dir_recursive(&source, &destination)
            } else {
                std::fs::copy(&source, &destination).map(|_| ())
            };
            match result {
                Ok(()) => pasted.push(destination),
                Err(error) => errors.push(format!("{}: {}", name, error)),
            }
        }
        self.files_refresh_dir(&dir);
        self.files_expand_ancestors(&dir);
        if let Some(first) = pasted.first() {
            self.files_selected = Some(first.clone());
        }
        if let Some(error) = errors.first() {
            self.status_level = StatusLevel::Error;
            self.status_message = tr!("粘贴失败: {}", error).into();
        } else if !pasted.is_empty() {
            self.status_level = StatusLevel::Success;
            self.status_message = tr!("已粘贴 {} 项", pasted.len()).into();
        }
    }

pub(super) fn files_delete(&mut self, path: &std::path::Path) {
        let result = if path.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        match result {
            Ok(()) => {
                self.files_close_tabs_under(path);
                self.files_drop_paths_under(path);
                if let Some(parent) = path.parent() {
                    self.files_refresh_dir(parent);
                }
                self.files_selected = None;
                self.status_level = StatusLevel::Success;
                self.status_message = tr!("已删除 {}", path.display()).into();
            }
            Err(error) => {
                self.status_level = StatusLevel::Error;
                self.status_message = tr!("删除失败: {}", error).into();
            }
        }
    }

    /// 删除文件/目录时关闭其下已打开的文件标签页（不再回写磁盘）。
    pub(super) fn files_close_tabs_under(&mut self, path: &std::path::Path) {
        let targets: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|workspace_tab| match workspace_tab {
                WorkspaceTab::Query(tab) => tab
                    .file_path
                    .as_ref()
                    .filter(|file| file.starts_with(path))
                    .map(|_| tab.id.clone()),
                _ => None,
            })
            .collect();
        for tab_id in targets {
            let Some(index) = self.tabs.iter().position(
                |workspace_tab| matches!(workspace_tab, WorkspaceTab::Query(tab) if tab.id == tab_id),
            ) else {
                continue;
            };
            self.close_workspace_tab_impl(index, false);
        }
    }

    /// 丢弃已删除路径下的绑定、展开状态与目录缓存。
    pub(super) fn files_drop_paths_under(&mut self, path: &std::path::Path) {
        let keep = |key: &str| !std::path::Path::new(key).starts_with(path);
        self.file_bindings.retain(|key, _| keep(key));
        self.files_expanded.retain(|key| keep(key));
        self.files_dir_children.retain(|key, _| keep(key));
        self.files_clipboard.retain(|item| !item.starts_with(path));
        if let Some(selected) = self.files_selected.clone() {
            if selected.starts_with(path) {
                self.files_selected = None;
            }
        }
        self.persist_file_bindings();
    }

    /// 文件面板右键菜单（entry=None 表示右键空白处）。
    pub(super) fn files_context_menu(&mut self, ui: &mut egui::Ui, entry: Option<&std::path::Path>) {
        ctx_menu_style(ui);
        let target_dir = self.files_target_dir(entry);
        if ui.button(tr!("新建文件夹")).clicked() {
            self.files_begin_new_entry(target_dir.clone(), true);
            ui.close();
        }
        if ui.button(tr!("新建 SQL 文件")).clicked() {
            self.files_begin_new_entry(target_dir.clone(), false);
            ui.close();
        }
        if let Some(path) = entry {
            ui.separator();
            if ui.button(tr!("重命名")).clicked() {
                self.files_begin_rename(path);
                ui.close();
            }
            if ui.button(tr!("删除")).clicked() {
                self.files_delete_confirm = Some(path.to_path_buf());
                ui.close();
            }
            ui.separator();
            if ui.button(tr!("复制")).clicked() {
                self.files_copy(path);
                ui.close();
            }
        }
        if !self.files_clipboard.is_empty() && ui.button(tr!("粘贴")).clicked() {
            self.files_paste(target_dir.clone());
            ui.close();
        }
        if let Some(path) = entry {
            ui.separator();
            if ui.button(tr!("在文件夹中显示")).clicked() {
                if let Some(parent) = path.parent() {
                    let _ = open::that(parent);
                }
                ui.close();
            }
            if ui.button(tr!("复制路径")).clicked() {
                ui.ctx().copy_text(path.to_string_lossy().to_string());
                ui.close();
            }
        }
        if let Some(dir) = target_dir {
            if ui.button(tr!("刷新")).clicked() {
                self.files_refresh_dir(&dir);
                ui.close();
            }
        }
    }

pub(super) fn render_files_entry_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.files_entry_dialog.clone() else { return };
        let title = match &dialog.kind {
            FilesEntryDialogKind::NewFolder { .. } => tr!("新建文件夹"),
            FilesEntryDialogKind::NewFile { .. } => tr!("新建 SQL 文件"),
            FilesEntryDialogKind::Rename { .. } => tr!("重命名"),
        };
        let mut submit = false;
        let mut cancel = false;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_min_width(320.0);
                ui.label(tr!("名称"));
                let hint = match &dialog.kind {
                    FilesEntryDialogKind::NewFolder { .. } => tr!("例如：归档脚本"),
                    FilesEntryDialogKind::NewFile { .. } => tr!("例如：daily_report.sql"),
                    FilesEntryDialogKind::Rename { .. } => "",
                };
                let response = ui.add(
                    egui::TextEdit::singleline(&mut dialog.name)
                        .id(egui::Id::new("files-entry-name"))
                        .hint_text(hint)
                        .desired_width(f32::INFINITY),
                );
                if !dialog.focus_requested {
                    response.request_focus();
                    dialog.focus_requested = true;
                }
                if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
                if let Some(error) = &dialog.error {
                    ui.colored_label(Color32::from_rgb(220, 80, 80), error);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if mini_button(
                        ui,
                        tr!("确定"),
                        mini_primary_style(&self.theme.colors, self.theme.fonts.sm),
                    )
                    .clicked()
                    {
                        submit = true;
                    }
                    if mini_button(
                        ui,
                        tr!("取消"),
                        mini_subtle_style(&self.theme.colors, self.theme.fonts.sm),
                    )
                    .clicked()
                    {
                        cancel = true;
                    }
                });
            });
        if cancel {
            self.files_entry_dialog = None;
        } else {
            self.files_entry_dialog = Some(dialog);
            if submit {
                self.files_apply_entry_dialog();
            }
        }
    }

pub(super) fn render_files_delete_confirm(&mut self, ctx: &egui::Context) {
        let Some(path) = self.files_delete_confirm.clone() else { return };
        let is_dir = path.is_dir();
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new(tr!("删除"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(tr!("确认删除 {} ？该操作不可撤销。", path.display()));
                if is_dir {
                    ui.label(tr!("删除文件夹会同时删除其中所有文件。"));
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if mini_button(
                        ui,
                        tr!("删除"),
                        mini_danger_style(&self.theme.colors, self.theme.fonts.sm),
                    )
                    .clicked()
                    {
                        confirm = true;
                    }
                    if mini_button(
                        ui,
                        tr!("取消"),
                        mini_subtle_style(&self.theme.colors, self.theme.fonts.sm),
                    )
                    .clicked()
                    {
                        cancel = true;
                    }
                });
            });
        if cancel {
            self.files_delete_confirm = None;
        } else if confirm {
            self.files_delete_confirm = None;
            self.files_delete(&path);
        }
    }

    /// 把文件标签页的编辑内容立即写回磁盘（关闭 / 切页前调用）。
    ///
    /// 返回 `false` 表示写入失败，或磁盘已被外部修改（此时只记录冲突、
    /// 不覆盖，交给冲突弹窗决定）。调用方在关闭标签页时应据此中止。
    pub(super) fn flush_file_tab_at(&mut self, index: usize) -> bool {
        let mut conflict: Option<(String, std::path::PathBuf)> = None;
        let mut write: Option<(std::path::PathBuf, String)> = None;
        if let Some(WorkspaceTab::Query(tab)) = self.tabs.get(index) {
            let Some(path) = tab.file_path.clone() else { return true };
            let saved = tab.file_saved_text.clone().unwrap_or_default();
            if tab.sql != saved {
                let disk_mtime = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
                let externally_modified = match (tab.file_disk_mtime, disk_mtime) {
                    // 读不到修改时间时不做冲突判断；文件被删除按新建处理。
                    (_, None) => false,
                    (Some(known), Some(current)) => current != known,
                    (None, Some(_)) => true,
                };
                if externally_modified {
                    conflict = Some((tab.id.clone(), path));
                } else {
                    write = Some((path, tab.sql.clone()));
                }
            }
        }
        if let Some((tab_id, path)) = conflict {
            self.file_conflict = Some(FileConflictState { tab_id, path });
            return false;
        }
        let Some((path, sql)) = write else { return true };
        match std::fs::write(&path, sql.as_bytes()) {
            Ok(()) => {
                if let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(index) {
                    tab.file_saved_text = Some(sql);
                    tab.file_disk_mtime = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
                    tab.file_dirty_since = None;
                }
                true
            }
            Err(error) => {
                self.status_level = StatusLevel::Error;
                self.status_message = tr!("保存文件失败: {}", format!("{}: {}", path.display(), error));
                false
            }
        }
    }

    /// 每帧推进文件标签页的自动保存：停止输入 800ms 后写回磁盘。
    pub(super) fn auto_save_file_tabs(&mut self, ctx: &egui::Context) {
        const AUTO_SAVE_DELAY: Duration = Duration::from_millis(800);
        if self.file_conflict.is_some() {
            return;
        }
        let mut dirty_wait: Option<Duration> = None;
        let mut writes: Vec<(usize, std::path::PathBuf)> = Vec::new();
        let mut conflicts: Vec<FileConflictState> = Vec::new();
        for (index, workspace_tab) in self.tabs.iter_mut().enumerate() {
            let WorkspaceTab::Query(tab) = workspace_tab else { continue };
            let Some(path) = tab.file_path.clone() else { continue };
            let saved = tab.file_saved_text.clone().unwrap_or_default();
            if tab.sql == saved {
                tab.file_dirty_since = None;
                continue;
            }
            let since = *tab.file_dirty_since.get_or_insert_with(Instant::now);
            let elapsed = since.elapsed();
            if elapsed < AUTO_SAVE_DELAY {
                dirty_wait = Some(AUTO_SAVE_DELAY - elapsed);
                continue;
            }
            let disk_mtime = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
            let externally_modified = match (tab.file_disk_mtime, disk_mtime) {
                // 文件被删除后按新建处理；读不到修改时间时不做冲突判断
                (_, None) => false,
                (Some(known), Some(current)) => current != known,
                (None, Some(_)) => true,
            };
            if externally_modified {
                conflicts.push(FileConflictState { tab_id: tab.id.clone(), path });
                tab.file_dirty_since = None;
                continue;
            }
            tab.file_dirty_since = None;
            writes.push((index, path));
        }
        for (index, path) in writes {
            let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(index) else { continue };
            match std::fs::write(&path, tab.sql.as_bytes()) {
                Ok(()) => {
                    tab.file_saved_text = Some(tab.sql.clone());
                    tab.file_disk_mtime =
                        std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
                }
                Err(error) => {
                    self.status_level = StatusLevel::Error;
                    self.status_message = tr!("自动保存失败: {}", error).into();
                }
            }
        }
        if let Some(conflict) = conflicts.into_iter().next() {
            self.file_conflict = Some(conflict);
        }
        if let Some(wait) = dirty_wait {
            ctx.request_repaint_after(wait.min(Duration::from_millis(200)));
        }
    }

pub(super) fn persist_file_bindings(&mut self) {
        save_versioned_json(&self.services, "file_bindings", &self.file_bindings);
    }

    /// 文件标签页顶部切换连接/库后，把绑定按文件路径持久化。
    pub(super) fn sync_file_binding_for_active_tab(&mut self) {
        let Some(WorkspaceTab::Query(tab)) = self.tabs.get(self.active_tab) else { return };
        let Some(path) = tab.file_path.clone() else { return };
        let key = Self::files_dir_key(&path);
        let current = FileBinding {
            connection_id: tab.connection_id.clone(),
            database: tab.database.clone(),
        };
        let changed = match self.file_bindings.get(&key) {
            Some(binding) => {
                binding.connection_id != current.connection_id
                    || binding.database != current.database
            }
            None => true,
        };
        if !changed {
            return;
        }
        self.file_bindings.insert(key, current);
        self.persist_file_bindings();
    }

    /// 自动保存发现磁盘已被外部修改时的选择窗口。
    pub(super) fn render_file_conflict_dialog(&mut self, ctx: &egui::Context) {
        let Some(conflict) = self.file_conflict.clone() else { return };
        let mut decision: Option<bool> = None; // true = 覆盖磁盘, false = 重新加载
        egui::Window::new(tr!("文件已被外部修改"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(tr!(
                    "{} 已被其他程序修改。请选择保留编辑器内容并覆盖磁盘，或重新加载磁盘内容。",
                    conflict.path.display()
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if mini_button(
                        ui,
                        tr!("覆盖磁盘"),
                        mini_danger_style(&self.theme.colors, self.theme.fonts.sm),
                    )
                    .clicked()
                    {
                        decision = Some(true);
                    }
                    if mini_button(
                        ui,
                        tr!("重新加载"),
                        mini_subtle_style(&self.theme.colors, self.theme.fonts.sm),
                    )
                    .clicked()
                    {
                        decision = Some(false);
                    }
                });
            });
        let Some(overwrite) = decision else { return };
        self.file_conflict = None;
        let Some(index) = self.tabs.iter().position(|tab| {
            matches!(tab, WorkspaceTab::Query(query) if query.id == conflict.tab_id)
        }) else {
            return;
        };
        let Some(WorkspaceTab::Query(tab)) = self.tabs.get_mut(index) else { return };
        if overwrite {
            match std::fs::write(&conflict.path, tab.sql.as_bytes()) {
                Ok(()) => {
                    tab.file_saved_text = Some(tab.sql.clone());
                    tab.file_disk_mtime = std::fs::metadata(&conflict.path)
                        .ok()
                        .and_then(|m| m.modified().ok());
                    tab.file_dirty_since = None;
                }
                Err(error) => {
                    self.status_level = StatusLevel::Error;
                    self.status_message = tr!("保存文件失败: {}", error).into();
                }
            }
        } else {
            match std::fs::read_to_string(&conflict.path) {
                Ok(raw) => {
                    let content = raw.strip_prefix('\u{feff}').unwrap_or(&raw).to_string();
                    tab.sql = content.clone();
                    tab.file_saved_text = Some(content);
                    tab.file_disk_mtime = std::fs::metadata(&conflict.path)
                        .ok()
                        .and_then(|m| m.modified().ok());
                    tab.file_dirty_since = None;
                }
                Err(error) => {
                    self.status_level = StatusLevel::Error;
                    self.status_message = tr!("无法读取文件 {}: {}", conflict.path.display(), error).into();
                }
            }
        }
    }

    /// 右侧文件面板：项目根 + 目录树，双击 .sql 打开文件标签页。
    pub(super) fn render_files_panel(&mut self, ui: &mut egui::Ui) {
        let palette = MacUiPalette::from(&self.theme);
        let mut action: Option<FilesPanelAction> = None;
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            let root_name = self
                .files_root
                .as_ref()
                .and_then(|root| root.file_name())
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| tr!("文件").to_string());
            ui.label(
                RichText::new(root_name)
                    .strong()
                    .size(palette.fonts.sm)
                    .color(palette.text),
            )
            .on_hover_text(
                self.files_root
                    .as_ref()
                    .map(|root| root.display().to_string())
                    .unwrap_or_default(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(6.0);
                if files_panel_icon_button(ui, "»", tr!("收起文件面板")) {
                    action = Some(FilesPanelAction::Collapse);
                }
                if self.files_root.is_some() {
                    if files_panel_icon_button(ui, "⟳", tr!("刷新")) {
                        action = Some(FilesPanelAction::Refresh);
                    }
                    if files_panel_icon_button(ui, "…", tr!("切换文件夹")) {
                        action = Some(FilesPanelAction::PickRoot);
                    }
                }
            });
        });
        ui.add_space(4.0);
        ui.separator();

        let Some(root) = self.files_root.clone() else {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                if mini_button(
                    ui,
                    tr!("打开文件夹"),
                    mini_primary_style(&self.theme.colors, self.theme.fonts.sm),
                )
                .clicked()
                {
                    action = Some(FilesPanelAction::PickRoot);
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new(tr!("选择一个文件夹作为项目根"))
                        .size(palette.fonts.xs)
                        .color(palette.weak_text),
                );
            });
            self.apply_files_panel_action(action);
            return;
        };

        let mut rows: Vec<FilePanelRow> = Vec::new();
        self.files_collect_rows(&root, 0, &mut rows);
        let row_height = 22.0;
        egui::ScrollArea::vertical()
            .id_salt("files-panel-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if rows.is_empty() {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(tr!("没有 .sql 文件"))
                                .size(palette.fonts.xs)
                                .color(palette.weak_text),
                        );
                    });
                }
                let width = ui.available_width().max(60.0);
                for row in &rows {
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(width, row_height), egui::Sense::click());
                    let selected = self.files_selected.as_deref() == Some(row.path.as_path());
                    if selected {
                        ui.painter().rect_filled(rect, 4.0, palette.selection_bg);
                    } else if response.hovered() {
                        ui.painter()
                            .rect_filled(rect, 4.0, palette.selection_bg.gamma_multiply(0.35));
                    }
                    let indent = 8.0 + row.depth as f32 * 14.0;
                    if row.is_dir {
                        ui.painter().text(
                            egui::pos2(rect.left() + indent, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            if row.expanded { "▾" } else { "▸" },
                            FontId::new(palette.fonts.xs, FontFamily::Proportional),
                            palette.weak_text,
                        );
                    }
                    let text_color = if selected {
                        palette.selection_text
                    } else {
                        palette.text
                    };
                    ui.painter().text(
                        egui::pos2(rect.left() + indent + 16.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        &row.name,
                        FontId::new(palette.fonts.sm, FontFamily::Proportional),
                        text_color,
                    );

                    if response.double_clicked() {
                        self.files_selected = Some(row.path.clone());
                        if row.is_dir {
                            self.files_toggle_dir(&row.path);
                        } else {
                            self.files_open_file(&row.path);
                        }
                    } else if response.clicked() {
                        self.files_selected = Some(row.path.clone());
                        if row.is_dir {
                            let pointer_x = ui
                                .input(|i| i.pointer.interact_pos())
                                .map(|pos| pos.x)
                                .unwrap_or(f32::MAX);
                            if pointer_x < rect.left() + indent + 16.0 {
                                self.files_toggle_dir(&row.path);
                            }
                        }
                    }

                    let menu_path = row.path.clone();
                    response.context_menu(|ui| {
                        self.files_context_menu(ui, Some(&menu_path));
                    });
                }
                // 列表下方空白区域：右键新建 / 粘贴
                let rest = ui.available_size();
                if rest.y > 0.0 {
                    let (_, blank_response) =
                        ui.allocate_exact_size(rest, egui::Sense::click());
                    blank_response.context_menu(|ui| {
                        self.files_context_menu(ui, None);
                    });
                }
            });
        self.apply_files_panel_action(action);
    }

pub(super) fn apply_files_panel_action(&mut self, action: Option<FilesPanelAction>) {
        match action {
            Some(FilesPanelAction::PickRoot) => self.files_pick_root(),
            Some(FilesPanelAction::Refresh) => self.files_refresh_open_dirs(),
            Some(FilesPanelAction::Collapse) => {
                self.files_panel_collapsed = true;
                let _ = self.services.save_ui_state("files_panel_collapsed", "1");
            }
            None => {}
        }
    }

    /// 把文件面板挂到窗口右侧；折叠时只保留 26px 竖条。
    pub(super) fn render_files_panel_panel(&mut self, ctx: &egui::Context) {
        let palette = MacUiPalette::from(&self.theme);
        let half_screen = (ctx.content_rect().width() * 0.45).max(220.0);
        if self.files_panel_collapsed {
            egui::SidePanel::right("files-panel-collapsed")
                .resizable(false)
                .exact_width(26.0)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(palette.sidebar_bg))
                .show(ctx, |ui| {
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(26.0, ui.available_height().max(26.0)),
                        egui::Sense::click(),
                    );
                    if response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if response.clicked() {
                        self.files_panel_collapsed = false;
                        let _ = self.services.save_ui_state("files_panel_collapsed", "0");
                    }
                    ui.painter().text(
                        egui::pos2(rect.center().x, rect.top() + 14.0),
                        egui::Align2::CENTER_CENTER,
                        "«",
                        FontId::new(13.0, FontFamily::Proportional),
                        palette.weak_text,
                    );
                });
            return;
        }
        let previous_width = self.files_panel_width;
        let panel = egui::SidePanel::right("files-panel")
            .resizable(true)
            .default_width(self.files_panel_width)
            .min_width(180.0)
            .max_width(half_screen)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(palette.sidebar_bg).inner_margin(egui::Margin {
                left: 0,
                right: 0,
                top: 28,
                bottom: 0,
            }))
            .show(ctx, |ui| self.render_files_panel(ui));
        let width = panel.response.rect.width().clamp(180.0, half_screen);
        self.files_panel_width = width;
        if (width - previous_width).abs() > 0.5 && ctx.input(|i| i.pointer.any_released()) {
            let _ = self
                .services
                .save_ui_state("files_panel_width", &format!("{width:.1}"));
        }
    }
}
