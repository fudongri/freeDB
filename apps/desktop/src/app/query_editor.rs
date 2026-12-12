//! SQL 编辑器渲染：语法高亮、自动补全触发、查找替换条。
//!
//! 从 app/mod.rs 拆出的纯渲染函数。

use super::*;
use super::table_view::*;
use super::style::*;
use super::structure::*;
use i18n::tr;

pub(super) fn sql_highlight_job_with_word_wrap(
    sql: &str,
    visuals: &egui::Visuals,
    max_width: f32,
    dark_variant: ui_theme::DarkVariant,
    light_variant: ui_theme::LightVariant,
    kind: Option<DatabaseKind>,
) -> egui::text::LayoutJob {
    let mut job = sql_highlight_job_with_font_size(sql, visuals, 13.0, dark_variant, light_variant, kind);
    job.wrap.max_width = max_width;
    job
}

pub(super) fn sql_highlight_job_with_word_wrap_from_ui(
    ui: &egui::Ui,
    sql: &str,
    max_width: f32,
    kind: Option<DatabaseKind>,
) -> egui::text::LayoutJob {
    let (dv, lv) = read_theme_variants(ui);
    sql_highlight_job_with_word_wrap(sql, ui.visuals(), max_width, dv, lv, kind)
}

pub(super) fn sql_highlight_job_with_font_size(
    sql: &str,
    visuals: &egui::Visuals,
    font_size: f32,
    dark_variant: ui_theme::DarkVariant,
    light_variant: ui_theme::LightVariant,
    kind: Option<DatabaseKind>,
) -> egui::text::LayoutJob {
    let palette = editor_palette(visuals, dark_variant, light_variant);
    let mut job = egui::text::LayoutJob::default();
    let default = TextFormat {
        font_id: FontId::new(font_size, FontFamily::Monospace),
        color: palette.text,
        ..Default::default()
    };
    let keyword = TextFormat {
        font_id: FontId::new(font_size, FontFamily::Monospace),
        color: palette.keyword,
        ..Default::default()
    };
    let string = TextFormat {
        font_id: FontId::new(font_size, FontFamily::Monospace),
        color: palette.string,
        ..Default::default()
    };
    let number = TextFormat {
        font_id: FontId::new(font_size, FontFamily::Monospace),
        color: palette.number,
        ..Default::default()
    };
    let comment = TextFormat {
        font_id: FontId::new(font_size, FontFamily::Monospace),
        color: palette.comment,
        ..Default::default()
    };

    let kind = kind.unwrap_or(DatabaseKind::MySql);
    let keywords = [
        "SELECT", "FROM", "WHERE", "ORDER", "BY", "GROUP", "HAVING", "LIMIT", "INSERT", "INTO",
        "VALUES", "UPDATE", "SET", "DELETE", "JOIN", "LEFT", "RIGHT", "INNER", "OUTER", "ON",
        "AS", "AND", "OR", "NOT", "NULL", "IS", "IN", "EXISTS", "CREATE", "ALTER", "DROP",
        "TABLE", "VIEW", "DATABASE", "SCHEMA", "INDEX", "PRIMARY", "KEY", "DISTINCT", "UNION",
        "ALL", "CASE", "WHEN", "THEN", "ELSE", "END", "LIKE", "DESC", "ASC", "OFFSET",
        // 存储过程/函数
        "BEGIN", "DECLARE", "IF", "WHILE", "LOOP", "REPEAT", "RETURN", "LEAVE", "ITERATE",
        "CALL", "PROCEDURE", "FUNCTION", "RETURNS", "DETERMINISTIC", "LANGUAGE", "COMMENT",
        "MODIFIES", "READS", "CONTAINS", "NO", "SQL", "DATA", "SECURITY",
        // 数据类型
        "VARCHAR", "CHAR", "INT", "INTEGER", "BIGINT", "SMALLINT", "TINYINT", "MEDIUMINT",
        "FLOAT", "DOUBLE", "DECIMAL", "NUMERIC", "TEXT", "BLOB", "LONGBLOB", "LONGTEXT",
        "DATE", "DATETIME", "TIMESTAMP", "TIME", "BOOLEAN", "BOOL", "JSON", "ENUM", "SET",
        "UNSIGNED", "SIGNED", "ZEROFILL", "CHARSET", "COLLATE",
        // 其他常用
        "AUTO_INCREMENT", "DEFAULT", "CONSTRAINT", "UNIQUE", "CHECK", "REFERENCES",
        "CASCADE", "RESTRICT", "GRANT", "REVOKE", "TRIGGER", "EVENT", "REPLACE",
        "TEMPORARY", "RENAME", "TRUNCATE", "EXPLAIN", "DESCRIBE", "SHOW", "USE",
    ];
    let dialect_keywords: &[&str] = match kind {
        DatabaseKind::Postgres => POSTGRES_KEYWORDS,
        DatabaseKind::Sqlite => SQLITE_KEYWORDS,
        DatabaseKind::MySql => &[],
        DatabaseKind::MongoDb => &[],
    };

    let mut i = 0;
    while i < sql.len() {
        let ch = sql[i..].chars().next().unwrap_or_default();
        let ch_len = ch.len_utf8();
        let rest = &sql[i..];

        // 行注释：MySQL 是 `-- ` / `#`，PG/SQLite 是 `--`，Mongo 是 `//`
        if is_line_comment_start(sql, i, kind) {
            let end = sql[i..]
                .find('\n')
                .map(|offset| i + offset)
                .unwrap_or(sql.len());
            job.append(&sql[i..end], 0.0, comment.clone());
            i = end;
            continue;
        }

        // 块注释（PostgreSQL 支持嵌套）
        if rest.starts_with("/*") {
            let end = block_comment_end(sql, i, kind);
            job.append(&sql[i..end], 0.0, comment.clone());
            i = end;
            continue;
        }

        // PostgreSQL 美元引号：$$...$$ / $tag$...$tag$
        if kind == DatabaseKind::Postgres
            && ch == '$'
            && let Some(end) = crate::sql_text::dollar_quote_byte_end(sql, i)
        {
            job.append(&sql[i..end], 0.0, string.clone());
            i = end;
            continue;
        }

        if ch == '\'' || ch == '"' || ch == '`' {
            let backslash = quote_uses_backslash(sql, i, ch, kind);
            let end = scan_quoted(sql, i, ch, backslash);
            job.append(&sql[i..end], 0.0, string.clone());
            i = end;
            continue;
        }

        if ch.is_ascii_digit()
            || (ch == '.' && sql[i + ch_len..].starts_with(|c: char| c.is_ascii_digit()))
        {
            let mut end = i + ch_len;
            while end < sql.len() {
                let next = sql[end..].chars().next().unwrap_or_default();
                if next.is_ascii_alphanumeric() || next == '.' || next == '_' {
                    end += next.len_utf8();
                } else {
                    break;
                }
            }
            job.append(&sql[i..end], 0.0, number.clone());
            i = end;
            continue;
        }

        if ch.is_ascii_alphabetic() || ch == '_' {
            let mut end = i + ch_len;
            while end < sql.len() {
                let next = sql[end..].chars().next().unwrap_or_default();
                if !(next.is_ascii_alphanumeric() || next == '_') {
                    break;
                }
                end += next.len_utf8();
            }
            let token = &sql[i..end];
            let upper = token.to_ascii_uppercase();
            let format = if keywords.contains(&upper.as_str())
                || dialect_keywords.contains(&upper.as_str())
            {
                keyword.clone()
            } else {
                default.clone()
            };
            job.append(token, 0.0, format);
            i = end;
            continue;
        }

        job.append(&sql[i..i + ch_len], 0.0, default.clone());
        i += ch_len;
    }
    job
}

/// PostgreSQL / SQLite 常用但通用表里没有的关键字。
const POSTGRES_KEYWORDS: &[&str] = &[
    "RETURNING", "CONFLICT", "LATERAL", "ILIKE", "SIMILAR", "MATERIALIZED", "GENERATED",
    "IDENTITY", "OVER", "FILTER", "WITHIN", "GROUPS", "TIES", "NULLS", "DO", "VACUUM",
    "ANALYZE", "COPY", "TABLESAMPLE", "JSONB", "UUID", "SERIAL", "BIGSERIAL", "TIMESTAMPTZ",
    "INTERVAL", "ANY", "SOME", "ARRAY", "EXCLUDED", "CONCURRENTLY", "OWNED", "CASCADE",
];

const SQLITE_KEYWORDS: &[&str] = &[
    "PRAGMA", "ATTACH", "DETACH", "WITHOUT", "ROWID", "STRICT", "UPSERT", "CONFLICT",
    "RETURNING", "GENERATED", "ALWAYS", "VIRTUAL", "REINDEX", "ABORT", "FAIL", "IGNORE",
];

/// 行注释起点（按方言）。
fn is_line_comment_start(sql: &str, i: usize, kind: DatabaseKind) -> bool {
    let rest = &sql[i..];
    match kind {
        DatabaseKind::MySql => {
            rest.starts_with('#')
                || (rest.starts_with("--")
                    && (rest.len() == 2 || rest.as_bytes()[2].is_ascii_whitespace()))
        }
        DatabaseKind::Postgres | DatabaseKind::Sqlite => rest.starts_with("--"),
        DatabaseKind::MongoDb => rest.starts_with("//"),
    }
}

/// 块注释结束位置（返回 `*/` 之后的 byte 下标）。PostgreSQL 支持嵌套。
fn block_comment_end(sql: &str, start: usize, kind: DatabaseKind) -> usize {
    let mut depth = 1usize;
    let mut i = start + 2;
    while i < sql.len() {
        if sql[i..].starts_with("*/") {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
            continue;
        }
        if kind == DatabaseKind::Postgres && sql[i..].starts_with("/*") {
            depth += 1;
            i += 2;
            continue;
        }
        i += sql[i..]
            .chars()
            .next()
            .map(|c| c.len_utf8())
            .unwrap_or(1);
    }
    sql.len()
}

/// 当前引号内是否把反斜杠当转义符。
fn quote_uses_backslash(sql: &str, quote_byte: usize, quote: char, kind: DatabaseKind) -> bool {
    match quote {
        '\'' => match kind {
            DatabaseKind::MySql | DatabaseKind::MongoDb => true,
            DatabaseKind::Sqlite => false,
            // PostgreSQL 只有 E'...' 前缀字符串使用反斜杠
            DatabaseKind::Postgres => {
                let bytes = sql.as_bytes();
                quote_byte >= 1
                    && matches!(bytes[quote_byte - 1], b'e' | b'E')
                    && (quote_byte < 2
                        || !(bytes[quote_byte - 2].is_ascii_alphanumeric()
                            || bytes[quote_byte - 2] == b'_'))
            }
        },
        '"' => matches!(kind, DatabaseKind::MySql | DatabaseKind::MongoDb),
        _ => kind == DatabaseKind::MongoDb,
    }
}

/// 扫描一段引号内容，返回闭合引号之后的 byte 下标。
fn scan_quoted(sql: &str, start: usize, quote: char, backslash: bool) -> usize {
    let mut i = start + quote.len_utf8();
    while i < sql.len() {
        let ch = sql[i..].chars().next().unwrap_or_default();
        let len = ch.len_utf8();
        if backslash && ch == '\\' {
            i += len
                + sql[i + len..]
                    .chars()
                    .next()
                    .map(|c| c.len_utf8())
                    .unwrap_or(0);
            continue;
        }
        if ch == quote {
            let next = i + len;
            // '' / "" / `` 成对转义，仍在字符串内
            if sql[next..].starts_with(quote) {
                i = next + quote.len_utf8();
                continue;
            }
            return next;
        }
        i += len;
    }
    sql.len()
}

pub(super) fn check_autocomplete_triggers(
    ui: &egui::Ui,
    editor_output: &egui::text_edit::TextEditOutput,
    tab: &mut QueryTabState,
    fonts: &ui_theme::FontSizes,
) {
    // 多光标模式下禁用智能提示
    if !tab.extra_cursors.is_empty() {
        tab.autocomplete.dismiss();
        return;
    }

    // 粘贴内容时不触发智能提示（Event::Paste 或 Cmd/Ctrl+V）
    let pasted = ui.input(|i| {
        i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))
            || (i.modifiers.command && i.key_pressed(egui::Key::V))
    });
    if pasted {
        tab.autocomplete.dismiss();
        return;
    }

    // 删除/撤销/剪切内容时不触发智能提示
    let destructive_edit = ui.input(|i| {
        i.events.iter().any(|e| {
            matches!(e, egui::Event::Cut)
                || matches!(
                    e,
                    egui::Event::Key {
                        key: egui::Key::Backspace | egui::Key::Delete,
                        pressed: true,
                        ..
                    }
                )
        }) || (i.modifiers.command
            && (i.key_pressed(egui::Key::Z) || i.key_pressed(egui::Key::X)))
    });
    if destructive_edit {
        tab.autocomplete.dismiss();
        return;
    }

    // 鼠标点击/选中不触发智能提示。注意：跳过 popup 内的点击，否则点击建议行会被误拦截。
    let mouse_click = ui.input(|i| {
        i.events.iter().find_map(|e| {
            match e {
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    pos,
                    ..
                } => Some(*pos),
                _ => None,
            }
        })
    });
    if let Some(click_pos) = mouse_click {
        let inside_popup = if tab.autocomplete.visible {
            tab.autocomplete
                .popup_rect
                .map(|r| r.contains(click_pos))
                .unwrap_or(false)
        } else {
            false
        };
        if !inside_popup {
            tab.autocomplete.dismiss();
            return;
        }
    }

    // 编辑器内容为空时关闭智能提示
    if tab.sql.is_empty() {
        tab.autocomplete.dismiss();
        return;
    }

    // 回车仅换行：不弹出、也不刷新候选面板
    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        tab.autocomplete.dismiss();
        return;
    }

    let ctx = ui.ctx();

    // Cmd+J 手动触发
    let cmd_j = ctx.input_mut(|input| {
        input.consume_shortcut(&egui::KeyboardShortcut::new(
            egui::Modifiers::COMMAND,
            egui::Key::J,
        )) || (input.modifiers.command && input.key_pressed(egui::Key::J))
    });

    let cursor = editor_output
        .cursor_range
        .map(|r| r.primary.index)
        .unwrap_or(0);
    let changed = editor_output.response.changed();
    let just_typed_dot = changed
        && cursor > 0
        && tab.sql.as_bytes().get(cursor.saturating_sub(1)) == Some(&b'.');

    // 逐键即时触发：每次文本变化都刷新候选；弹窗已可见时，
    // 光标移动（方向键等）也同步刷新前缀与锚点。
    if !(changed || cmd_j || just_typed_dot || tab.autocomplete.visible) {
        return;
    }

    tab.cursor_range = editor_output.cursor_range;
    let prefix = SqlContextParser::current_token_prefix(&tab.sql, cursor);
    let prefix_start = cursor.saturating_sub(prefix.chars().count());

    tab.autocomplete.prefix = prefix;
    tab.autocomplete.prefix_start_index = prefix_start;
    if cmd_j || changed || just_typed_dot {
        tab.autocomplete.selected_index = 0;
        tab.autocomplete.clicked_index = None;
        tab.autocomplete.visible = true;
    }

    // Anchor position: 使用 galley 计算光标实际屏幕位置，放在当前光标下一行
    let galley = &editor_output.galley;
    let galley_offset = editor_output.galley_pos.to_vec2();

    let cursor_screen_rect = if let Some(cursor_range) = &editor_output.cursor_range {
        let font_id = FontId::new(fonts.code, FontFamily::Monospace);
        let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font_id));
        let gutter_row_height = row_height + QUERY_EDITOR_LINE_SPACING;
        let cursor_rect = egui::text_selection::text_cursor_state::cursor_rect(
            galley, &cursor_range.primary, gutter_row_height,
        );
        cursor_rect.translate(galley_offset)
    } else {
        editor_output.response.rect
    };

    // 放在光标所在行的下方（下一行起始位置）
    let anchor_x = cursor_screen_rect.left();
    let anchor_y = cursor_screen_rect.bottom();
    tab.autocomplete.anchor_pos = Some(egui::pos2(anchor_x, anchor_y));
}

pub(super) fn is_column_autocomplete_context(context: &SqlContext) -> bool {
    matches!(
        context,
        SqlContext::AfterColumnDot { .. }
            | SqlContext::SelectClause
            | SqlContext::WhereClause
            | SqlContext::OrderGroupClause
    )
}

pub(super) fn build_query_autocomplete_suggestions(
    tab: &QueryTabState,
    schema_cache: &SchemaCache,
    db_kind: Option<DatabaseKind>,
    autocomplete_usage: &AutocompleteUsageMemory,
    loading_autocomplete_columns: &HashSet<String>,
) -> Vec<AutocompleteSuggestion> {
    let cursor = tab
        .cursor_range
        .map(|r| r.primary.index)
        .unwrap_or(tab.sql.chars().count());
    let mut suggestions = AutocompleteEngine::suggest(
        &tab.sql,
        cursor,
        schema_cache,
        tab.connection_id.as_deref(),
        tab.database.as_deref(),
        db_kind,
        Some(autocomplete_usage),
    );

    let context = SqlContextParser::parse(&tab.sql, cursor);
    if !is_column_autocomplete_context(&context) {
        return suggestions;
    }
    let Some(connection_id) = tab.connection_id.as_deref() else {
        return suggestions;
    };
    let Some(kind) = db_kind else {
        return suggestions;
    };
    let Some(table_ref) =
        parse_simple_select_table(&tab.sql, connection_id, tab.database.as_deref(), kind)
    else {
        return suggestions;
    };
    if schema_cache
        .columns_for_table(Some(connection_id), tab.database.as_deref(), &table_ref.table)
        .is_some()
    {
        return suggestions;
    }
    let load_key = DesktopApp::autocomplete_table_load_key(&table_ref);
    if loading_autocomplete_columns.contains(&load_key) {
        suggestions.push(AutocompleteSuggestion::new(
            tr!("正在加载字段...").to_string(),
            SuggestionKind::Loading,
        ));
    }
    suggestions
}

/// 提取编辑器渲染为独立函数，支持带/不带左侧面板的两种布局
pub(super) fn render_query_editor(
    ui: &mut egui::Ui,
    tab: &mut QueryTabState,
    palette: &EditorPalette,
    colors: &ui_theme::ThemeColors,
    fonts: &ui_theme::FontSizes,
    editor_inner_height: f32,
    action: &mut TabUiAction,
    schema_cache: &SchemaCache,
    db_kind: Option<DatabaseKind>,
    autocomplete_usage: &mut AutocompleteUsageMemory,
    loading_autocomplete_columns: &HashSet<String>,
) {
    // ── 折叠：刷新候选 + 渲染前安全展开 + 构造显示文本 ──
    // 方言用于折叠与高亮（PG 的 $$ / 注释规则、SQLite 的字符串规则等）
    tab.database_kind = db_kind.unwrap_or(DatabaseKind::MySql);
    tab.refresh_folds();

    // 渲染前安全展开：光标/选区/额外光标命中折叠区 → 移除对应折叠
    {
        let fold_hit_indices: Option<Vec<usize>> = tab.fold_display.as_ref().map(|d| {
            let hit = |idx: usize| d.region_contains_sql_idx(idx);
            let cursor_hits = tab
                .cursor_range
                .map(|r| hit(r.primary.index) || hit(r.secondary.index))
                .unwrap_or(false);
            // extra_cursors 为 display 空间，换算回 sql 空间再判命中
            let extra_hits = tab.extra_cursors.iter().any(|c| {
                let p = d.display_to_sql(c.primary.index);
                let s = d.display_to_sql(c.secondary.index);
                hit(p) || hit(s)
            });
            if cursor_hits || extra_hits {
                let mut to_remove: Vec<usize> = Vec::new();
                for (i, f) in tab.folded.iter().enumerate() {
                    let c = tab.fold_candidates.iter().find(|c| {
                        c.open_line == f.open_line
                            && crate::fold::fold_content_hash(&tab.sql, c) == f.content_hash
                    });
                    if let Some(c) = c {
                        // FoldCandidate.hide_start/hide_end 为 byte index，换算回 char index 再判命中
                        let bs = crate::fold::byte_to_char(&tab.sql, c.hide_start);
                        let be = crate::fold::byte_to_char(&tab.sql, c.hide_end);
                        if hit(bs) || hit(be.saturating_sub(1)) {
                            to_remove.push(i);
                        }
                    }
                }
                Some(to_remove)
            } else {
                None
            }
        }).flatten();
        if let Some(indices) = fold_hit_indices {
            for &i in indices.iter().rev() {
                tab.folded.remove(i);
            }
            tab.refresh_folds();
            // 强制重建 display（sql 未变，需手动失效快照）
            tab.fold_display_sql_snapshot.clear();
            // extra_cursors 是 display 空间索引，折叠被移除后 display 结构已变、旧索引失效；
            // 若沿用会把 display 索引误当 sql 索引用，复制编辑会写坏 sql。折叠是视图操作，
            // 清空多光标让其重新创建。
            tab.extra_cursors.clear();
        }
    }

    // 构造显示文本并缓存：快照与 sql 不一致时重建
    if tab.fold_display_sql_snapshot != tab.sql {
        tab.fold_display = crate::fold::build_display(&tab.sql, &tab.folded, &tab.fold_candidates);
        tab.fold_display_sql_snapshot = tab.sql.clone();
    }
    let has_folds = tab.fold_display.is_some();

    let font_id = FontId::new(fonts.code, FontFamily::Monospace);
    let row_height = ui.fonts_mut(|fonts| fonts.row_height(&font_id));
    let logical_line_count = tab
        .fold_display
        .as_ref()
        .map(|d| d.text.split('\n').count().max(1))
        .unwrap_or_else(|| tab.sql.split('\n').count().max(1));
    let gutter_digits = logical_line_count.to_string().len().max(2);
    let gutter_sample = "9".repeat(gutter_digits);
    let gutter_text_width = ui.fonts_mut(|fonts| {
        fonts
            .layout(
                gutter_sample,
                font_id.clone(),
                palette.line_number,
                f32::INFINITY,
            )
            .rect
            .width()
    });
    let gutter_width = (gutter_text_width + 28.0 + 18.0).max(56.0 + 18.0);
    let gutter_row_height = row_height + QUERY_EDITOR_LINE_SPACING;

    // ── 查找/替换栏 ──
    let find_bar_height = if tab.find.open {
        let bar_h = if tab.find.show_replace { 64.0 } else { 32.0 };
        let bar_rect = egui::Rect::from_min_size(
            ui.cursor().min,
            egui::vec2(ui.available_width(), bar_h),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar_rect), |ui| {
            // 折叠存在时查找基于显示文本（独立 clone，避免 &mut tab 冲突）
            let find_bar_display = if has_folds {
                tab.fold_display.as_ref().map(|d| d.text.clone())
            } else {
                None
            };
            render_editor_find_bar(ui, tab, colors, fonts, find_bar_display.as_deref());
        });
        bar_h + 4.0
    } else {
        0.0
    };

    let remaining_editor_height = (editor_inner_height - find_bar_height).max(40.0);

    // If find is open, recompute matches when sql changes (skip live regex recompute)
    // 折叠存在时基于显示文本计算匹配，避免匹配落在被折叠的隐藏内容里
    if tab.find.open && !tab.find.find_text.is_empty() {
        if tab.find.use_regex && tab.find.regex_pending {
            tab.find.regex_debounce_frame += 1;
            if tab.find.regex_debounce_frame >= 15 {
                if let Some(d) = &tab.fold_display {
                    tab.find.recompute(&d.text);
                } else {
                    tab.find.recompute(&tab.sql);
                }
                tab.find.regex_pending = false;
            }
        } else if !tab.find.use_regex {
            let changed = if let Some(d) = &tab.fold_display {
                tab.find.matches.is_empty() || tab.find.last_sql != d.text
            } else {
                tab.find.matches.is_empty() || tab.find.last_sql != tab.sql
            };
            if changed {
                if let Some(d) = &tab.fold_display {
                    tab.find.recompute(&d.text);
                } else {
                    tab.find.recompute(&tab.sql);
                }
            }
        }
    }

    let _current_line = if let Some(d) = &tab.fold_display {
        let display_text = d.text.as_str();
        let display_cursor = tab.cursor_range.map(|r| {
            egui::text::CCursorRange::two(
                egui::text::CCursor::new(d.sql_to_display(r.secondary.index)),
                egui::text::CCursor::new(d.sql_to_display(r.primary.index)),
            )
        });
        current_line_number(display_text, display_cursor)
    } else {
        current_line_number(&tab.sql, tab.cursor_range)
    };

    // 查找高亮在 TextEdit 之后绘制，当前命中使用 IntelliJ 风格的蓝底浅描边
    let match_bg = colors.search_match_bg;
    let match_stroke = colors.search_match_stroke;
    let current_match_bg = colors.search_current_match_bg;
    let current_match_stroke = colors.search_current_match_stroke;

    // SQL 高亮结果按（文本内容 + 主题 + 行高）缓存：layouter 每帧都会被调用，
    // 大脚本下每帧重新分词/建 TextFormat 会明显占用 CPU。
    let highlight_cache_id = egui::Id::new(("sql-highlight-job", &tab.id));
    let mut layouter = |ui: &egui::Ui,
                        buf: &dyn egui::TextBuffer,
                        wrap_width: f32| {
        use std::hash::{Hash, Hasher};
        let text = buf.as_str();
        let (dv, lv) = read_theme_variants(ui);
        let dark = ui.visuals().dark_mode;
        let line_height_bits = gutter_row_height.to_bits();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut hasher);
        let text_hash = hasher.finish();
        let cached = ui.data(|data| {
            data.get_temp::<(
                u64,
                bool,
                Option<DatabaseKind>,
                ui_theme::DarkVariant,
                ui_theme::LightVariant,
                u32,
                egui::text::LayoutJob,
            )>(highlight_cache_id)
        });
        let mut job = match cached {
            Some((hash, cached_dark, cached_kind, cached_dv, cached_lv, cached_line_h, job))
                if hash == text_hash
                    && cached_dark == dark
                    && cached_kind == db_kind
                    && cached_dv == dv
                    && cached_lv == lv
                    && cached_line_h == line_height_bits =>
            {
                job
            }
            _ => {
                let mut job = sql_highlight_job_with_font_size(
                    text,
                    ui.visuals(),
                    13.0,
                    dv,
                    lv,
                    db_kind,
                );
                for section in &mut job.sections {
                    section.format.line_height = Some(gutter_row_height);
                    // 垂直居中：配合本地 epaint patch，让字距在字形上下均匀分布
                    // （否则默认 Bottom 对齐会把额外行距全堆在行底，与行号中心错位）
                    section.format.valign = egui::Align::Center;
                }
                ui.data_mut(|data| {
                    data.insert_temp(
                        highlight_cache_id,
                        (text_hash, dark, db_kind, dv, lv, line_height_bits, job.clone()),
                    )
                });
                job
            }
        };
        job.wrap.max_width = wrap_width;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };

    ui.set_min_height(remaining_editor_height);
    let gutter_rect = egui::Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(gutter_width, remaining_editor_height),
    );
    let editor_rect = egui::Rect::from_min_size(
        ui.cursor().min + egui::vec2(gutter_width, 0.0),
        egui::vec2((ui.available_width() - gutter_width).max(0.0), remaining_editor_height),
    );

    // 编辑器整体区域（行号 gutter + 文本区，屏幕坐标）：点击其内滚动条/行号
    // 不算"编辑器外部"，不触发失焦；文本区之外才交焦点。
    let editor_region = egui::Rect::from_min_max(gutter_rect.min, editor_rect.max);

    let mut gutter_rows: Vec<(f32, usize)> = Vec::new();
    let mut gutter_line_offsets: HashMap<usize, usize> = HashMap::new();

    // 预计算可视行数（基于稳定的编辑器高度，避免在 ScrollArea 内部
    // 使用 ui.available_height() 导致滚动时帧间抖动）
    // inner_margin(symmetric(12, 10)) 上下各 10px，共 20px
    let editor_content_height = (remaining_editor_height - 20.0).max(20.0);
    let visible_rows = ((editor_content_height / gutter_row_height).ceil() as usize).max(1);

    // 编辑器（独立 ScrollArea，不与外层嵌套）
    ui.scope_builder(egui::UiBuilder::new().max_rect(editor_rect), |ui| {
        egui::Frame::new()
            .fill(palette.editor_bg)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                let available_height = ui.available_height();

                let scroll_area_output = egui::ScrollArea::vertical()
                    .id_salt(format!("query-editor-scroll-{}", tab.id))
                    .max_height(available_height)
                    .animated(false)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let editor_available_width = ui.available_width();
                        let saved_cursor = tab.cursor_range;
                        // For multi-cursor edit replication: snapshot before TextEdit processes input.
                        // Clone sql BEFORE giving a &mut to TextEdit (avoids borrow conflict).
                        // 折叠存在时禁用多光标复制（display 空间的复制会错位），见 task-5 计划说明
                        let old_sql_for_replication = if !tab.extra_cursors.is_empty() && !has_folds {
                            Some(tab.sql.clone())
                        } else {
                            None
                        };
                        let old_cursor_for_replication = tab.cursor_range;

                        // 帧首构造编辑器 buffer：有折叠绑定显示文本（帧末回写），无折叠直接绑定 sql
                        let mut editor_buf: String = tab
                            .fold_display
                            .as_ref()
                            .map(|d| d.text.clone())
                            .unwrap_or_default();
                        // TextEdit 内部 state 光标始终为 display 空间；无折叠时二者相同
                        let saved_cursor_display = if let Some(d) = &tab.fold_display {
                            saved_cursor.map(|r| {
                                egui::text::CCursorRange::two(
                                    egui::text::CCursor::new(d.sql_to_display(r.secondary.index)),
                                    egui::text::CCursor::new(d.sql_to_display(r.primary.index)),
                                )
                            })
                        } else {
                            saved_cursor
                        };
                        let editor_id = egui::Id::from(format!("query-editor-{}", tab.id));

                        // Detect Option+primary interaction BEFORE TextEdit consumes events.
                        // egui's TextEdit internally calls pointer_interaction() which checks
                        // any_pressed() WITHOUT any modifier check — it will always start a
                        // drag-to-select on primary press, even when Option/Alt is held.
                        // The InteractionSnapshot (clicked/dragged) is computed once per frame
                        // and cannot be undone, BUT we can call ctx.stop_dragging() to clear
                        // is_being_dragged for the editor, which prevents the selection from
                        // extending across frames during Option+drag.
                        let option_interacting = {
                            let alt_held = ui.ctx().input(|i| i.modifiers.alt);
                            let primary_down = ui.ctx().input(|i| i.pointer.primary_down());
                            let primary_pressed = ui.ctx().input(|i| i.pointer.primary_pressed());
                            alt_held && (primary_down || primary_pressed)
                        };
                        if option_interacting {
                            // Stop any ongoing drag on this editor to prevent
                            // TextEdit's pointer_interaction from extending the selection
                            // via is_being_dragged on subsequent frames.
                            ui.ctx().stop_dragging();

                            // Pre-show: restore internal cursor state to prevent drift.
                            if let Some(mut state) = TextEdit::load_state(ui.ctx(), editor_id) {
                                state.cursor.set_char_range(saved_cursor_display);
                                state.store(ui.ctx(), editor_id);
                            }
                        }

                        // 折叠存在时绑定局部 editor_buf（帧末回写），否则直接绑定 tab.sql（无折叠路径行为不变）
                        let mut te = if has_folds {
                            TextEdit::multiline(&mut editor_buf)
                        } else {
                            TextEdit::multiline(&mut tab.sql)
                        };
                        te = te
                            .id(editor_id)
                            .code_editor()
                            .font(FontId::new(fonts.code, FontFamily::Monospace))
                            .text_color(palette.text)
                            .margin(egui::Margin::ZERO)
                            .frame(false)
                            .layouter(&mut layouter)
                            .desired_width(editor_available_width)
                            .desired_rows(visible_rows)
                            .hint_text("");
                        let mut output = te.show(ui);

                        // Post-show: undo any visual selection TextEdit created during
                        // Option+drag by overriding output cursor_range and resetting
                        // the persistent state back to the pre-show cursor.
                        if option_interacting {
                            output.cursor_range = saved_cursor;
                            if let Some(mut state) = TextEdit::load_state(ui.ctx(), editor_id) {
                                state.cursor.set_char_range(saved_cursor_display);
                                state.store(ui.ctx(), editor_id);
                            }
                        }

                        // Shift+单击 SQL 里的表名 → 看 DDL；Cmd/Ctrl+单击 → 打开表
                        let modifier_click = ui.input(|i| {
                            if i.pointer.primary_clicked()
                                && (i.modifiers.shift || i.modifiers.command)
                            {
                                Some((i.pointer.interact_pos(), i.modifiers.shift))
                            } else {
                                None
                            }
                        });
                        if let Some((Some(pos), ddl_mode)) = modifier_click {
                            if editor_rect.contains(pos) {
                                if let Some(connection_id) = tab.connection_id.clone() {
                                    let galley_local = pos - output.galley_pos;
                                    let clicked = output.galley.cursor_from_pos(galley_local);
                                    let sql_index = tab
                                        .fold_display
                                        .as_ref()
                                        .map(|d| d.display_to_sql(clicked.index))
                                        .unwrap_or(clicked.index);
                                    if let Some((qualifier, table)) =
                                        table_reference_token_at(&tab.sql, sql_index)
                                    {
                                        let database = tab.database.clone();
                                        let resolved = match qualifier.as_deref() {
                                            Some(q) if schema_cache.is_known_table(
                                                Some(&connection_id),
                                                Some(q),
                                                database.as_deref(),
                                                &table,
                                            ) =>
                                            {
                                                Some((database.clone(), Some(q.to_string())))
                                            }
                                            Some(q) if schema_cache.is_known_table(
                                                Some(&connection_id),
                                                None,
                                                Some(q),
                                                &table,
                                            ) =>
                                            {
                                                Some((Some(q.to_string()), None))
                                            }
                                            Some(_) => None,
                                            None if schema_cache.is_known_table(
                                                Some(&connection_id),
                                                None,
                                                database.as_deref(),
                                                &table,
                                            ) =>
                                            {
                                                Some((database.clone(), None))
                                            }
                                            None => None,
                                        };
                                        if let Some((db, schema)) = resolved {
                                            let is_view = schema_cache.is_view_of(
                                                Some(&connection_id),
                                                db.as_deref(),
                                                &table,
                                            );
                                            *action = if ddl_mode {
                                                TabUiAction::OpenTableDdl {
                                                    connection_id,
                                                    database: db,
                                                    schema,
                                                    table,
                                                    is_view,
                                                }
                                            } else {
                                                TabUiAction::OpenTableData {
                                                    connection_id,
                                                    database: db,
                                                    schema,
                                                    table,
                                                    is_view,
                                                }
                                            };
                                        }
                                    }
                                }
                            }
                        }

                        // 点击编辑器整体区域外（工具栏/结果表等）→ 失焦并取消选中。
                        // 编辑器行号 gutter、文本区、滚动条构成的 editor_region 内不算外部。
                        release_text_edit_on_outside_click(ui, &output.response, Some(editor_region));

                        // 折叠时复制选中：egui 内建 Copy 从 editor_buf（display 文本）切片，
                        // 复制得到的是含 … 的省略版；这里把 display 选中范围映射回 sql 空间，
                        // 从 tab.sql 切片真实内容覆盖剪贴板（同帧最后一个 CopyText 命令生效）。
                        if has_folds {
                            let copy_event = ui
                                .input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
                            let copy_shortcut =
                                ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::C));
                            if (copy_event || copy_shortcut)
                                && ui.ctx().memory(|m| m.has_focus(editor_id))
                            {
                                if let Some(state) = TextEdit::load_state(ui.ctx(), editor_id) {
                                    if let Some(range) = state.cursor.char_range() {
                                        let disp_range = range.as_sorted_char_range();
                                        if disp_range.start < disp_range.end {
                                            if let Some(d) = &tab.fold_display {
                                                let sql_start = d.display_to_sql(disp_range.start);
                                                let sql_end = d.display_to_sql(disp_range.end);
                                                let real: String = tab
                                                    .sql
                                                    .chars()
                                                    .skip(sql_start)
                                                    .take(sql_end - sql_start)
                                                    .collect();
                                                ui.ctx().copy_text(real);
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // 帧末回写：display 编辑 → tab.sql（折叠存在时）。
                        // 先在借用范围内计算出 sql 空间编辑，再结束借用后写回。
                        if has_folds {
                            let sql_edit: Option<(usize, usize, String)> =
                                tab.fold_display.as_ref().and_then(|d| {
                                    if editor_buf != d.text {
                                        find_edit_with_cursor(&d.text, &editor_buf, None).map(
                                            |(dd, de, ins)| {
                                                crate::fold::map_display_edit_to_sql(
                                                    d, &tab.sql, dd, de, &ins,
                                                )
                                            },
                                        )
                                    } else {
                                        None
                                    }
                                });
                            if let Some((sd, se, s_ins)) = sql_edit {
                                // map 返回 sql char 索引；(0,0,"") 表示编辑触及折叠区，忽略等待安全展开
                                if !(s_ins.is_empty() && sd == 0 && se == 0) {
                                    let max = tab.sql.chars().count();
                                    let sd = sd.min(max);
                                    let se = se.min(max);
                                    let mut new_sql: Vec<char> = tab.sql.chars().collect();
                                    let ins_chars: Vec<char> = s_ins.chars().collect();
                                    new_sql.splice(sd..se, ins_chars.iter().cloned());
                                    tab.sql = new_sql.into_iter().collect();
                                    tab.refresh_folds();
                                    tab.fold_display_sql_snapshot.clear();
                                }
                            }
                        }

                        // 光标换算回 sql 坐标（output.cursor_range 为 display 空间；
                        // option_interacting 时已整体覆盖为 sql 空间的 saved_cursor）
                        if !option_interacting {
                            if let Some(d) = &tab.fold_display {
                                output.cursor_range = output.cursor_range.map(|r| {
                                    egui::text::CCursorRange::two(
                                        egui::text::CCursor::new(d.display_to_sql(r.secondary.index)),
                                        egui::text::CCursor::new(d.display_to_sql(r.primary.index)),
                                    )
                                });
                            }
                        }
                        tab.cursor_range = output.cursor_range;

                        // 右键点击时：若点击位置在已选区域内则保留选择，否则移动光标
                        if output.response.secondary_clicked() {
                            if let Some(pointer_pos) = ui.input(|i| i.pointer.latest_pos()) {
                                let galley_local = pointer_pos - output.galley_pos;
                                let ccursor = output.galley.cursor_from_pos(galley_local);
                                // ccursor 为 display 空间；tab.cursor_range 为 sql 空间，换算后比较
                                let ccursor_sql = if let Some(d) = &tab.fold_display {
                                    egui::text::CCursor::new(d.display_to_sql(ccursor.index))
                                } else {
                                    ccursor
                                };
                                let current_range = tab.cursor_range;
                                let click_in_selection = current_range.is_some_and(|r| {
                                    !r.is_empty() && {
                                        let (start, end) = if r.primary.index <= r.secondary.index {
                                            (r.primary.index, r.secondary.index)
                                        } else {
                                            (r.secondary.index, r.primary.index)
                                        };
                                        ccursor_sql.index >= start && ccursor_sql.index <= end
                                    }
                                });
                                if !click_in_selection {
                                    let new_range = egui::text::CCursorRange::one(ccursor);
                                    // TextEdit state 保持 display 空间
                                    if let Some(mut state) = TextEdit::load_state(ui.ctx(), editor_id) {
                                        state.cursor.set_char_range(Some(new_range));
                                        state.store(ui.ctx(), editor_id);
                                    }
                                    // tab.cursor_range 存 sql 空间
                                    if let Some(d) = &tab.fold_display {
                                        let new_sql_range = egui::text::CCursorRange::one(
                                            egui::text::CCursor::new(d.display_to_sql(ccursor.index)),
                                        );
                                        tab.cursor_range = Some(new_sql_range);
                                    } else {
                                        tab.cursor_range = Some(new_range);
                                    }
                                }
                            }
                        }

                        // SQL 变化后重新计算查找匹配（修复编辑 SQL 后高亮偏移过期的问题）
                        // 折叠存在时 last_sql 存的是 display 文本，与 editor_buf 比较
                        if tab.find.open && !tab.find.find_text.is_empty() && !tab.find.use_regex {
                            let changed = if has_folds {
                                tab.find.last_sql != editor_buf
                            } else {
                                tab.find.last_sql != tab.sql
                            };
                            if changed {
                                if has_folds {
                                    tab.find.recompute(&editor_buf);
                                } else {
                                    tab.find.recompute(&tab.sql);
                                }
                            }
                        }

                        // 通过 painter 绘制查找匹配高亮（单次遍历 glyphs，O(glyphs) 复杂度）
                        let mut current_match_rect: Option<egui::Rect> = None;
                        if tab.find.open && !tab.find.find_text.is_empty() && !tab.find.matches.is_empty() {
                            let galley = &output.galley;
                            let gp = output.galley_pos;
                            let find_painter = ui.painter().with_clip_rect(output.text_clip_rect);
                            let matches = &tab.find.matches;
                            let current_idx = tab.find.current_index;
                            let mut match_idx = 0usize;
                            let mut byte_offset = 0usize;
                            for placed_row in &galley.rows {
                                let row_pos = placed_row.pos;
                                let mut row_segments: Vec<(usize, egui::Rect)> = Vec::new();
                                for glyph in &placed_row.glyphs {
                                    let char_start = byte_offset;
                                    let char_end = char_start + glyph.chr.len_utf8();
                                    byte_offset = char_end;
                                    // 跳过已过期的匹配
                                    while match_idx < matches.len() && matches[match_idx].1 <= char_start {
                                        match_idx += 1;
                                    }
                                    // 检查当前 glyph 是否与某个匹配重叠
                                    let mut check_idx = match_idx;
                                    while check_idx < matches.len() && matches[check_idx].0 < char_end {
                                        let (m_start, m_end) = matches[check_idx];
                                        if char_start < m_end && char_end > m_start {
                                            let lr = glyph.logical_rect();
                                            let glyph_rect = egui::Rect::from_min_max(
                                                egui::pos2(gp.x + row_pos.x + lr.min.x, gp.y + row_pos.y + lr.min.y),
                                                egui::pos2(gp.x + row_pos.x + lr.max.x, gp.y + row_pos.y + lr.max.y),
                                            );
                                            if let Some((last_idx, last_rect)) = row_segments.last_mut() {
                                                if *last_idx == check_idx && glyph_rect.min.x <= last_rect.max.x + 1.0 {
                                                    *last_rect = last_rect.union(glyph_rect);
                                                } else {
                                                    row_segments.push((check_idx, glyph_rect));
                                                }
                                            } else {
                                                row_segments.push((check_idx, glyph_rect));
                                            }
                                        }
                                        check_idx += 1;
                                    }
                                }
                                for (segment_idx, segment_rect) in row_segments {
                                    let is_current_match = segment_idx == current_idx;
                                    let bg = if is_current_match { current_match_bg } else { match_bg };
                                    find_painter.rect_filled(segment_rect, 2.0, bg);
                                    let stroke = if is_current_match {
                                        Stroke::new(1.0, current_match_stroke)
                                    } else {
                                        Stroke::new(1.0, match_stroke)
                                    };
                                    find_painter.rect_stroke(
                                        segment_rect,
                                        2.0,
                                        stroke,
                                        egui::StrokeKind::Inside,
                                    );
                                    if is_current_match {
                                        current_match_rect = Some(
                                            current_match_rect.map_or(segment_rect, |r| r.union(segment_rect)),
                                        );
                                    }
                                }
                                if placed_row.ends_with_newline {
                                    byte_offset += 1;
                                }
                            }
                        }

                        gutter_rows.clear();
                        gutter_line_offsets.clear();
                        let mut visual_line = 1usize;
                        let mut byte_offset_acc = 0usize;
                        for row in &output.galley.rows {
                            // 空文本时 LayoutJob 无 section，layout_section 不会把空行高设为
                            // line_height，首行 height() 为 0，行号中心会贴顶偏上；
                            // 用 gutter_row_height 兜底使空内容时行号 1 也垂直居中于标准行。
                            let row_h = if row.height() <= 0.0 {
                                gutter_row_height
                            } else {
                                row.height()
                            };
                            let center_y = output.galley_pos.y + row.pos.y + row_h * 0.5;
                            gutter_rows.push((center_y, visual_line));
                            gutter_line_offsets.entry(visual_line).or_insert(byte_offset_acc);
                            byte_offset_acc += row.char_count_including_newline();
                            if row.ends_with_newline {
                                visual_line += 1;
                            }
                        }

                        // 若当前匹配在可视区域外，触发滚动
                        if let Some(mr) = current_match_rect {
                            let visible = output.text_clip_rect;
                            let should_scroll_to_match = tab.find.request_scroll_to_current
                                || mr.min.y < visible.min.y || mr.max.y > visible.max.y
                                || mr.min.x < visible.min.x || mr.max.x > visible.max.x
                            ;
                            if should_scroll_to_match {
                                ui.scroll_to_rect(mr, Some(egui::Align::Center));
                                tab.find.request_scroll_to_current = false;
                            }
                        }

                        // --- Multi-cursor edit replication ---
                        // undo/redo 帧跳过复制：egui undoer 快照只记录 te.show() 内部
                        // 主光标编辑后的状态（多光标复制在其后发生），Cmd+Z 撤销时
                        // find_edit_with_cursor 会把"恢复历史文本"的跨处变化误判为主光标
                        // 一次编辑并复制到所有 extra 光标，破坏文本。且撤销后 extra 光标
                        // 基于旧文本空间漂移，一并清空成单光标。
                        let undo_redo_pressed = ui.input(|i| {
                            i.modifiers.command
                                && (i.key_pressed(egui::Key::Z) || i.key_pressed(egui::Key::Y))
                        });
                        if undo_redo_pressed {
                            tab.extra_cursors.clear();
                        }
                        // 复制发生帧会重建 output.galley 为"全光标编辑后"文本（见下方），
                        // 因此本帧 tab.cursor_range / tab.extra_cursors（同为全编辑空间）可直接
                        // 用于渲染，无需 primary_edited 快照——旧快照方案只对齐光标位置，extra
                        // 行文本仍慢一帧，表现为"主行先显示、extra 行慢一帧"。
                        if let Some(ref old_sql_text) = old_sql_for_replication {
                            if !undo_redo_pressed
                                && old_sql_text != &tab.sql
                                && !tab.extra_cursors.is_empty()
                            {
                                let old_primary_idx = old_cursor_for_replication
                                    .map(|r| r.primary.index);
                                if let Some((del_start, del_end, inserted)) =
                                    find_edit_with_cursor(old_sql_text, &tab.sql, old_primary_idx)
                                {
                                    let new_primary = replicate_edit_to_extra_cursors(
                                        old_sql_text,
                                        &mut tab.sql,
                                        old_cursor_for_replication,
                                        &mut tab.extra_cursors,
                                        del_start,
                                        del_end,
                                        &inserted,
                                    );
                                    // 复制完成后重建本帧 galley：te.show() 布局的 galley 只含主光标
                                    // 编辑，extra 光标的复制编辑在之后才写入 tab.sql。若不重建，主行
                                    // 文本当帧显示、extra 行下一帧才更新（"输入不同步"）。重建为全编辑
                                    // 后文本后，主/extra 行文本与本帧 cursor_range/extra_cursors
                                    // （同为全编辑空间）一致，光标位置也正确。
                                    // 但 te.show() 已把旧 galley 推入绘制命令，重建后需用背景色
                                    // 擦除旧文本区域并重绘新 galley，本帧屏幕文本才同步。
                                    let new_width = output.galley.size().x;
                                    let old_galley = std::mem::replace(
                                        &mut output.galley,
                                        layouter(ui, &tab.sql, new_width),
                                    );
                                    // 擦除新旧 galley 的并集区域：新 galley 内由重绘覆盖，
                                    // 新区域之外若有旧文本残留（如 extra 编辑缩短文本）也一并擦掉
                                    let erase_rect = egui::Rect::from_min_size(
                                        output.galley_pos,
                                        old_galley.size(),
                                    )
                                    .union(egui::Rect::from_min_size(
                                        output.galley_pos,
                                        output.galley.size(),
                                    ));
                                    let repaint_painter = ui
                                        .painter()
                                        .with_clip_rect(output.text_clip_rect);
                                    repaint_painter.rect_filled(
                                        erase_rect,
                                        0.0,
                                        palette.editor_bg,
                                    );
                                    repaint_painter.galley(
                                        output.galley_pos,
                                        output.galley.clone(),
                                        palette.text,
                                    );
                                    // Update primary cursor to account for all edits,
                                    // not just the single edit TextEdit saw at the
                                    // primary cursor location.
                                    if let Some(range) = new_primary {
                                        tab.cursor_range = Some(range);
                                        if let Some(mut state) = TextEdit::load_state(ui.ctx(), editor_id) {
                                            state.cursor.set_char_range(tab.cursor_range);
                                            state.store(ui.ctx(), editor_id);
                                        }
                                    }
                                }
                            }
                        }

                                // 拖选时自动滚动：检测鼠标是否在编辑器边缘
                                // 用非空选区区分拖选和单击，避免点击第一行时误触发
                                // 用 ui.clip_rect()（可见视口）替代 editor_rect（内容坐标）
                                let viewport = ui.clip_rect();
                                if let Some(pointer_pos) = ui.ctx().pointer_latest_pos() {
                                    let has_selection = output.cursor_range.as_ref().is_some_and(|r| !r.is_empty());
                                    let primary_down = ui.ctx().input(|i| i.pointer.primary_down());
                                    let has_focus = output.response.has_focus();
                                    let is_dragging = primary_down && has_selection;
                                    let rel_y = pointer_pos.y - viewport.top();
                                    let edge_zone = row_height * 2.0;
                                    if is_dragging && has_focus {
                                        if rel_y < edge_zone {
                                            // 靠近顶部，向上滚动（正 delta）
                                            let speed = ((edge_zone - rel_y) / edge_zone * 8.0).ceil();
                                            ui.scroll_with_delta(egui::vec2(0.0, speed));
                                        } else if rel_y > viewport.height() - edge_zone {
                                            // 靠近底部，向下滚动（负 delta）
                                            let speed = ((rel_y - (viewport.height() - edge_zone)) / edge_zone * 8.0).ceil();
                                            ui.scroll_with_delta(egui::vec2(0.0, -speed));
                                        }
                                    }
                                }

                                // 右键菜单：执行选中SQL
                                let is_executing = tab.cancel_flag.is_some();
                                output.response.context_menu(|ui| {
                                    ctx_menu_style(ui);
                                    let has_selection = tab.cursor_range
                                        .is_some_and(|r| !r.is_empty());
                                    let chrome = mac_ui_palette_from_ui(ui);
                                    let font_id = FontId::new(fonts.xl, FontFamily::Proportional);
                                    // 光标所在语句（以分号为界）：“当前语句”系列共用同一判定
                                    let stmt_at_cursor = find_statement_at_cursor_for(
                                        &tab.sql,
                                        tab.cursor_range,
                                        db_kind.unwrap_or(DatabaseKind::MySql),
                                    );

                                    // 1) 执行当前语句（置顶）
                                    if let Some(stmt) = &stmt_at_cursor {
                                        let mut stmt_job = egui::text::LayoutJob::default();
                                        stmt_job.append(tr!("▶ 执行当前语句"), 0.0, TextFormat { font_id: font_id.clone(), color: chrome.text, ..Default::default() });
                                        if ui.add_enabled(!is_executing, egui::Button::new(stmt_job)).clicked() {
                                            *action = TabUiAction::ExecuteQuery(ExecuteMode::Explicit(stmt.clone()));
                                            ui.close();
                                        }
                                    }
                                    // 2) 执行选中语句
                                    let can_execute = has_selection && !is_executing;
                                    let mut job = egui::text::LayoutJob::default();
                                    job.append(tr!("▶ 执行选中语句"), 0.0, TextFormat { font_id: font_id.clone(), color: chrome.text, ..Default::default() });
                                    job.append(&format!("    {}+R", MOD_KEY), 0.0, TextFormat { font_id: font_id.clone(), color: chrome.weak_text, ..Default::default() });
                                    if ui.add_enabled(can_execute, egui::Button::new(job)).clicked() {
                                        let selected = tab.cursor_range
                                            .and_then(|r| if !r.is_empty() { Some(r.slice_str(&tab.sql).to_string()) } else { None });
                                        *action = TabUiAction::ExecuteQuery(ExecuteMode::Selection(selected));
                                        ui.close();
                                    }
                                    // 3) 当前语句执行计划：EXPLAIN 光标所在语句（与执行当前语句取同一段）
                                    if let Some(stmt) = &stmt_at_cursor {
                                        let mut explain_job = egui::text::LayoutJob::default();
                                        explain_job.append(tr!("🔍 当前语句执行计划"), 0.0, TextFormat { font_id: font_id.clone(), color: chrome.text, ..Default::default() });
                                        if ui.add_enabled(!is_executing, egui::Button::new(explain_job)).clicked() {
                                            *action = TabUiAction::ExplainQuery(ExecuteMode::Selection(Some(stmt.clone())));
                                            ui.close();
                                        }
                                        // 4) AI：优化/解释当前语句
                                        let mut opt_job = egui::text::LayoutJob::default();
                                        opt_job.append(tr!("✨ 优化当前语句（AI）"), 0.0, TextFormat { font_id: font_id.clone(), color: chrome.text, ..Default::default() });
                                        if ui.add_enabled(!is_executing, egui::Button::new(opt_job)).clicked() {
                                            *action = TabUiAction::AiOptimizeStatement(stmt.clone());
                                            ui.close();
                                        }
                                        let mut explain_ai_job = egui::text::LayoutJob::default();
                                        explain_ai_job.append(tr!("💡 解释当前语句（AI）"), 0.0, TextFormat { font_id: font_id.clone(), color: chrome.text, ..Default::default() });
                                        if ui.add_enabled(!is_executing, egui::Button::new(explain_ai_job)).clicked() {
                                            *action = TabUiAction::AiExplainStatement(stmt.clone());
                                            ui.close();
                                        }
                                    }
                                });
                                if tab.editor_focus_requested {
                                    output.response.request_focus();
                                    if let Some(target) = tab.autocomplete_cursor_target.take() {
                                        // 光标放到自动补全选中词之后（target 为 sql 空间，TextEdit state 需 display 空间）
                                        let cursor_pos = if let Some(d) = &tab.fold_display {
                                            egui::text::CCursor::new(d.sql_to_display(target))
                                        } else {
                                            egui::text::CCursor::new(target)
                                        };
                                        if let Some(mut state) = TextEdit::load_state(ui.ctx(), editor_id) {
                                            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor_pos)));
                                            state.store(ui.ctx(), editor_id);
                                        }
                                    } else {
                                        // 光标放到文本末尾
                                        let cursor_pos = if let Some(d) = &tab.fold_display {
                                            egui::text::CCursor::new(d.text.chars().count())
                                        } else {
                                            egui::text::CCursor::new(tab.sql.len())
                                        };
                                        if let Some(mut state) = TextEdit::load_state(ui.ctx(), editor_id) {
                                            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor_pos)));
                                            state.store(ui.ctx(), editor_id);
                                        }
                                    }
                                    tab.editor_focus_requested = false;
                                }

                                // --- Column block selection (Alt+drag) ---
                                {
                                    let alt_held = ui.ctx().input(|i| i.modifiers.alt);
                                    let pointer_pos = ui.ctx().pointer_latest_pos();
                                    let primary_down = ui.ctx().input(|i| i.pointer.primary_down());
                                    let primary_pressed = ui.ctx().input(|i| i.pointer.primary_pressed());

                                    // --- Option+drag: generate cursors on each row ---
                                    // Option+press without drag: add/remove single cursor
                                    // Option+drag: generate a cursor on each visible line from start to current

                                    // Use TextEdit's galley for cursor positioning to ensure
                                    // consistent layout with the rendered text.
                                    let galley_for_drag = output.galley.clone();
                                    let galley_pos_for_drag = output.galley_pos;
                                    let galley_opt = alt_held.then(|| {
                                        let local_pos = pointer_pos?;
                                        if !editor_rect.contains(local_pos) { return None; }
                                        Some((local_pos, galley_for_drag.clone()))
                                    }).flatten();

                                    if let Some((pos, galley)) = &galley_opt {
                                        let galley_local = egui::pos2(
                                            pos.x - galley_pos_for_drag.x,
                                            pos.y - galley_pos_for_drag.y,
                                        );
                                        let ccursor = galley.cursor_from_pos(galley_local.to_vec2());
                                        let layout = galley.layout_from_cursor(ccursor);
                                        let row_x = galley.rows.get(layout.row)
                                            .map(|r| r.pos.x + r.x_offset(layout.column))
                                            .unwrap_or(0.0);

                                        if primary_pressed {
                                            // Option+press: start drag tracking.
                                            // Do NOT toggle cursor here — cursor is toggled on
                                            // release (mouse up) when there was no drag.
                                            tab.option_drag_start = Some(OptionDragStart {
                                                ccursor,
                                                start_line: layout.row,
                                                x: row_x,
                                            });
                                        } else if let Some(ref mut drag) = tab.option_drag_start {
                                            if primary_down {
                                                // Option+drag: rebuild extra_cursors for lines from start_line to current
                                                let start_line = drag.start_line;
                                                let end_line = layout.row;
                                                let (from, to) = if start_line <= end_line {
                                                    (start_line, end_line)
                                                } else {
                                                    (end_line, start_line)
                                                };

                                                // Clear old extra cursors and regenerate for the spanned lines.
                                                // Skip primary cursor's own row to avoid double-cursor.
                                                // tab.cursor_range 为 sql 空间，galley 为 display 空间，需换算
                                                let primary_row = {
                                                    tab.cursor_range.map(|cr| {
                                                        let p = if let Some(d) = &tab.fold_display {
                                                            egui::text::CCursor::new(d.sql_to_display(cr.primary.index))
                                                        } else {
                                                            cr.primary
                                                        };
                                                        galley.layout_from_cursor(p).row
                                                    })
                                                };
                                                tab.extra_cursors.clear();
                                                for line_idx in from..=to {
                                                    if primary_row == Some(line_idx) {
                                                        continue;
                                                    }
                                                    if let Some(row) = galley.rows.get(line_idx) {
                                                        // Skip empty rows (e.g., trailing newline creates an extra row with no glyphs)
                                                        if row.glyphs.is_empty() {
                                                            continue;
                                                        }
                                                        // Find cursor at the drag's x position on this row
                                                        let row_local = egui::pos2(drag.x, row.min_y() + row.height() * 0.5);
                                                        let c = galley.cursor_from_pos(row_local.to_vec2());
                                                        tab.extra_cursors.push(egui::text::CCursorRange::one(c));
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    // Clear option_drag_start when drag ends (mouse up)
                                    // If Option is still held and no significant drag happened,
                                    // toggle single cursor at the press position (click without drag).
                                    if !primary_down {
                                        if let Some(ref drag) = tab.option_drag_start {
                                            if alt_held {
                                                // Toggle add/remove at drag start position
                                                let near_idx = tab.extra_cursors.iter().position(|c| {
                                                    (c.primary.index as isize - drag.ccursor.index as isize).abs() <= 3
                                                    || (c.secondary.index as isize - drag.ccursor.index as isize).abs() <= 3
                                                });
                                                if let Some(idx) = near_idx {
                                                    tab.extra_cursors.remove(idx);
                                                } else {
                                                    tab.extra_cursors.push(egui::text::CCursorRange::one(drag.ccursor));
                                                }
                                            }
                                        }
                                        tab.option_drag_start = None;
                                    }

                                    // Clear extra cursors on plain click or Escape
                                    let escape_pressed = ui.ctx().input(|i| i.key_pressed(egui::Key::Escape));
                                    if (primary_pressed && !alt_held) || escape_pressed {
                                        tab.column_block = None;
                                        tab.extra_cursors.clear();
                                        tab.option_drag_start = None;
                                    }
                                }

                                // --- Extra cursor rendering (multi-cursor) ---
                                if !tab.extra_cursors.is_empty() {
                                    let galley = &output.galley;
                                    let painter = ui.painter();
                                    let offset = output.galley_pos.to_vec2();

                                    // 复制发生帧已重建 output.galley 为"全光标编辑后"文本，
                                    // 本帧 tab.cursor_range / tab.extra_cursors 同为全编辑空间，
                                    // 可直接用于渲染，无需 primary_edited 快照。
                                    // Re-draw primary cursor (non-blinking) to cover
                                    // TextEdit's blinking cursor with matching style.
                                    // tab.cursor_range 为 sql 空间，渲染需 display 空间
                                    if let Some(cr) = tab.cursor_range {
                                        let primary_disp = if let Some(d) = &tab.fold_display {
                                            egui::text::CCursor::new(d.sql_to_display(cr.primary.index))
                                        } else {
                                            cr.primary
                                        };
                                        let r = egui::text_selection::text_cursor_state::cursor_rect(
                                            &galley, &primary_disp, gutter_row_height,
                                        );
                                        egui::text_selection::visuals::paint_cursor_end(
                                            painter, ui.visuals(), r.translate(offset),
                                        );
                                    }

                                    // Draw extra cursors with the same style.
                                    for extra in &tab.extra_cursors {
                                        let r = egui::text_selection::text_cursor_state::cursor_rect(
                                            &galley, &extra.primary, gutter_row_height,
                                        );
                                        egui::text_selection::visuals::paint_cursor_end(
                                            painter, ui.visuals(), r.translate(offset),
                                        );
                                    }
                                }

                                // --- Autocomplete trigger detection ---
                                if output.response.has_focus() {
                                    check_autocomplete_triggers(ui, &output, tab, fonts);
                                }
                            });  // ScrollArea.show 结束，返回 ScrollAreaOutput
                    
                    // --- Autocomplete popup rendering (inside Frame, outside ScrollArea) ---
                    if tab.autocomplete.visible {
                        let mut suggestions = build_query_autocomplete_suggestions(
                            tab,
                            schema_cache,
                            db_kind,
                            autocomplete_usage,
                            loading_autocomplete_columns,
                        );
                        // 表清单还在后台加载时给出明确反馈，避免“什么都不弹”像功能坏了
                        if suggestions.is_empty() {
                            let schema_loading = ui.data(|data| {
                                data.get_temp::<bool>(egui::Id::new("schema_loading"))
                                    .unwrap_or(false)
                            });
                            if schema_loading {
                                suggestions.push(AutocompleteSuggestion::new(
                                    tr!("正在加载表...").to_string(),
                                    SuggestionKind::Loading,
                                ));
                            } else if tab
                                .connection_id
                                .as_deref()
                                .is_some_and(|connection_id| !schema_cache.has_tables(connection_id))
                            {
                                // 表清单彻底为空：提示用户手动刷新，而不是静默无候选
                                suggestions.push(AutocompleteSuggestion::new(
                                    tr!("未加载到表，请在侧边栏刷新连接").to_string(),
                                    SuggestionKind::Loading,
                                ));
                            }
                        }

                        if suggestions.is_empty() {
                            tab.autocomplete.dismiss();
                        } else {
                            let pal = autocomplete_palette_from_ui(ui);

                            if let Some((selected_label, selected, cursor_offset)) = render_autocomplete_popup(
                                ui.ctx(),
                                &mut tab.autocomplete,
                                &suggestions,
                                &pal,
                            ) {
                                let cursor = tab
                                    .cursor_range
                                    .map(|r| r.primary.index)
                                    .unwrap_or(tab.sql.chars().count());
                                let (new_sql, new_cursor) = apply_autocomplete_suggestion(
                                    &tab.sql,
                                    cursor,
                                    tab.autocomplete.prefix_start_index,
                                    &selected,
                                    cursor_offset,
                                );
                                tab.sql = new_sql;
                                autocomplete_usage.record(&selected_label);
                                tab.autocomplete.dismiss();
                                // new_cursor 为 sql 空间；TextEdit state 需 display 空间。
                                // 补全写回后折叠状态可能变化，需刷新并重建 display。
                                tab.refresh_folds();
                                let rebuilt = crate::fold::build_display(
                                    &tab.sql,
                                    &tab.folded,
                                    &tab.fold_candidates,
                                );
                                let display_cursor = match (&rebuilt, &tab.fold_display) {
                                    (Some(d), _) => d.sql_to_display(new_cursor),
                                    (None, _) => new_cursor,
                                };
                                tab.fold_display = rebuilt;
                                tab.fold_display_sql_snapshot = tab.sql.clone();
                                let eid = egui::Id::from(format!("query-editor-{}", tab.id));
                                if let Some(mut state) = TextEdit::load_state(ui.ctx(), eid) {
                                    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(display_cursor))));
                                    state.store(ui.ctx(), eid);
                                }
                            }
                        }
                    }
                    
                    scroll_area_output  // 返回ScrollArea的输出给Frame
            })  // Frame.show 结束，返回 InnerResponse<ScrollAreaOutput>
    }).inner.inner;  // allocate_ui_at_rect返回InnerResponse，提取最内层的ScrollAreaOutput

    // 行号跟随 TextEdit 实际 galley 行位置绘制，避免长文本时自估算累计误差
    {
        let is_executing = tab.cancel_flag.is_some();
        let painter = ui.painter();
        let clip_painter = painter.with_clip_rect(gutter_rect);
        clip_painter.rect_filled(gutter_rect, 0.0, palette.gutter_bg);
        let text_x = gutter_rect.right() - 26.0;
        // 整个 gutter 统一一次分配用于交互检测，避免逐按钮 allocate_rect 导致抖动
        let gutter_resp = ui.allocate_rect(gutter_rect, egui::Sense::click());
        let pointer_pos = gutter_resp.hovered().then(|| ui.ctx().pointer_latest_pos()).flatten();
        // 计算所有语句起始位置
        let stmt_starts = find_all_statement_starts(&tab.sql);
        // 语句起始字符索引 → visual_line 映射
        // 折叠时 gutter_line_offsets 是 display 空间，sci 是 sql 空间，需先换算
        let mut stmt_line_map: HashMap<usize, usize> = HashMap::new();
        for &sci in &stmt_starts {
            let disp_sci = if let Some(d) = &tab.fold_display {
                d.sql_to_display(sci)
            } else {
                sci
            };
            if let Some((&vl, _)) = gutter_line_offsets.iter()
                .filter(|(_, off)| **off <= disp_sci)
                .max_by_key(|(_, off)| **off)
            {
                stmt_line_map.insert(sci, vl);
            }
        }
        // 每个 visual_line 对应的语句起始字符索引（用于点击时定位语句）
        let mut line_stmt_map: HashMap<usize, usize> = HashMap::new();
        for (&sci, &vl) in &stmt_line_map {
            line_stmt_map.entry(vl).or_insert(sci);
        }
        let play_lines: HashSet<usize> = stmt_line_map.values().copied().collect();
        // 光标所在语句的起始行（用于图标/行号高亮）
        let cursor_char_idx = tab.cursor_range.map(|r| r.primary.index).unwrap_or(0);
        let cursor_stmt_line = stmt_starts.iter().rev()
            .find(|&&sci| sci <= cursor_char_idx)
            .and_then(|sci| stmt_line_map.get(sci).copied());
        let mut last_line: Option<usize> = None;
        let mut hover_stmt_line: Option<usize> = None;
        let mut clicked_stmt_line: Option<usize> = None;
        let mut clicked_fold_line: Option<usize> = None;
        // 折叠箭头：视觉行 → (候选 open_line, 是否已折叠)
        // 仅显示"当前可见"的候选：嵌套折叠的内层被外层隐藏时不画箭头；
        // 折叠压缩行号时，通过 fold_display 把候选首行 sql 索引换算到视觉行，
        // 避免箭头画错位置（普通行、省略行均无箭头）。
        let mut fold_arrows: HashMap<usize, (usize, bool)> = HashMap::new();
        {
            for c in &tab.fold_candidates {
                let header_sql = crate::fold::char_line_start(&tab.sql, c.open_line);
                // 首行起始 char 是否落在已折叠区域内（被外层折叠隐藏）
                let hidden = tab
                    .fold_display
                    .as_ref()
                    .is_some_and(|d| d.region_contains_sql_idx(header_sql));
                if hidden {
                    continue;
                }
                let is_folded = tab.folded.iter().any(|f| f.open_line == c.open_line);
                let disp_header = tab
                    .fold_display
                    .as_ref()
                    .map(|d| d.sql_to_display(header_sql))
                    .unwrap_or(header_sql);
                if let Some((&vl, _)) = gutter_line_offsets
                    .iter()
                    .filter(|(_, off)| **off <= disp_header)
                    .max_by_key(|(_, off)| **off)
                {
                    // or_insert：同一视觉行多个候选时保留首个（与点击处理 find 一致）
                    fold_arrows.entry(vl).or_insert((c.open_line, is_folded));
                }
            }
        }
        for (center_y, line) in &gutter_rows {
            if last_line == Some(*line) {
                continue;
            }
            last_line = Some(*line);
            if center_y + gutter_row_height * 0.5 < gutter_rect.top()
                || center_y - gutter_row_height * 0.5 > gutter_rect.bottom()
            {
                continue;
            }
            let is_play_line = play_lines.contains(line) && !is_executing;
            // 已折叠区域首行（折叠块头部行）gutter 高亮标注；先于播放行绘制，同行动作时可被其覆盖
            if let Some(&(_, is_folded)) = fold_arrows.get(line) {
                if is_folded {
                    let highlight_rect = egui::Rect::from_min_max(
                        egui::pos2(gutter_rect.left() + 2.0, center_y - gutter_row_height * 0.5),
                        egui::pos2(gutter_rect.right() - 2.0, center_y + gutter_row_height * 0.5),
                    );
                    clip_painter.rect_filled(highlight_rect, colors.radius_md, palette.current_line_bg);
                }
            }
            // 所有语句起始行显示背景高亮
            if is_play_line {
                let highlight_rect = egui::Rect::from_min_max(
                    egui::pos2(gutter_rect.left() + 2.0, center_y - gutter_row_height * 0.5),
                    egui::pos2(gutter_rect.right() - 2.0, center_y + gutter_row_height * 0.5),
                );
                clip_painter.rect_filled(highlight_rect, colors.radius_md, palette.current_line_bg);
            }
            // 语句起始行左侧显示执行按钮（交互由 gutter_resp 统一处理）
            if is_play_line {
                let play_rect = egui::Rect::from_center_size(
                    egui::pos2(gutter_rect.left() + 10.0, *center_y),
                    egui::vec2(gutter_row_height - 4.0, gutter_row_height - 4.0),
                );
                let play_hovered = pointer_pos.is_some_and(|p| play_rect.contains(p));
                if play_hovered {
                    hover_stmt_line = Some(*line);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if play_hovered && gutter_resp.clicked() {
                    clicked_stmt_line = Some(*line);
                }
                let play_color = if play_hovered {
                    colors.accent_button_text
                } else if cursor_stmt_line == Some(*line) {
                    palette.line_number_active
                } else {
                    palette.line_number
                };
                clip_painter.text(
                    play_rect.center(),
                    Align2::CENTER_CENTER,
                    "▶",
                    FontId::new(fonts.code * 0.7, FontFamily::Monospace),
                    play_color,
                );
            }
            // 行号始终显示（右侧）
            let num_active = cursor_stmt_line == Some(*line) || hover_stmt_line == Some(*line);
            clip_painter.text(
                egui::pos2(text_x, *center_y),
                Align2::RIGHT_CENTER,
                line.to_string(),
                FontId::new(fonts.code, FontFamily::Monospace),
                if num_active { palette.line_number_active } else { palette.line_number },
            );
            // 折叠箭头（行号右侧，贴 gutter 右缘）；交互由 gutter_resp 统一处理
            if let Some(&(open_line, is_folded)) = fold_arrows.get(line) {
                let fold_arrow_x = gutter_rect.right() - 14.0;
                let icon = if is_folded {
                    egui::include_image!("../../assets/svg/chevron-right.svg")
                } else {
                    egui::include_image!("../../assets/svg/chevron-down.svg")
                };
                egui::Image::new(icon)
                    .fit_to_exact_size(egui::vec2(11.0, 11.0))
                    .tint(colors.weak_text)
                    .paint_at(ui, egui::Rect::from_center_size(
                        egui::pos2(fold_arrow_x, *center_y),
                        egui::vec2(11.0, 11.0),
                    ));
                let arrow_rect = egui::Rect::from_center_size(
                    egui::pos2(fold_arrow_x, *center_y),
                    egui::vec2(18.0, gutter_row_height),
                );
                if arrow_rect.contains(pointer_pos.unwrap_or(egui::pos2(-9999.0, -9999.0))) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if gutter_resp.clicked() {
                        clicked_fold_line = Some(open_line);
                    }
                }
            }
        }
        // 统一处理点击（移到循环外避免 borrow 冲突）
        if let Some(line) = clicked_stmt_line {
            if let Some(&sci) = line_stmt_map.get(&line) {
                let eid = egui::Id::from(format!("query-editor-{}", tab.id));
                // sci 为 sql 空间；TextEdit state 需 display 空间
                let display_sci = if let Some(d) = &tab.fold_display {
                    d.sql_to_display(sci)
                } else {
                    sci
                };
                if let Some(mut state) = TextEdit::load_state(ui.ctx(), eid) {
                    state.cursor.set_char_range(Some(
                        egui::text::CCursorRange::one(egui::text::CCursor::new(display_sci)),
                    ));
                    state.store(ui.ctx(), eid);
                }
                if let Some(stmt) = find_statement_at_index_for(
                    &tab.sql,
                    sci,
                    db_kind.unwrap_or(DatabaseKind::MySql),
                ) {
                    *action = TabUiAction::ExecuteQuery(ExecuteMode::Explicit(stmt));
                }
            }
        }
        // 折叠箭头点击：折叠/展开（只增删 tab.folded，不改 sql）
        if let Some(line) = clicked_fold_line {
            let candidate = tab.fold_candidates.iter().find(|c| c.open_line == line);
            if let Some(c) = candidate {
                let is_folded = tab.folded.iter().any(|f| f.open_line == line);
                if is_folded {
                    tab.folded.retain(|f| f.open_line != line);
                } else {
                    tab.folded.push(crate::fold::FoldRegion {
                        open_line: c.open_line,
                        content_hash: crate::fold::fold_content_hash(&tab.sql, c),
                    });
                }
                tab.refresh_folds();
                // 强制重建 display：sql 未变，需手动失效快照让下一帧 build_display
                tab.fold_display_sql_snapshot.clear();
                // extra_cursors 是 display 空间索引，折叠/展开改变 display 结构后旧索引失效，
                // 复制逻辑会误把它们当 sql 索引写坏文本，需清空让其重新创建。
                tab.extra_cursors.clear();
                // 清空 undoer：egui 撤销快照存的是 display 文本，折叠/展开改变 display 结构后
                // 旧快照与新的 display 不匹配，undo 会把含 … 的折叠态文本写回 sql（内容被破坏）。
                // 折叠是视图操作，清空编辑撤销链让 undo 从当前折叠结构重新开始。
                let editor_id = egui::Id::from(format!("query-editor-{}", tab.id));
                if let Some(mut state) = TextEdit::load_state(ui.ctx(), editor_id) {
                    state.clear_undoer();
                    state.store(ui.ctx(), editor_id);
                }
            }
        }
    }
}

/// 程序化替换编辑器文本前，手动压入一个撤销点，保证 Cmd+Z 能恢复。
pub(super) fn push_query_editor_undo(ctx: &egui::Context, tab_id: &str, previous: &str) {
    let editor_id = egui::Id::from(format!("query-editor-{tab_id}"));
    if let Some(mut state) = egui::TextEdit::load_state(ctx, editor_id) {
        let mut undoer = state.undoer();
        undoer.add_undo(&previous.to_string());
        state.set_undoer(undoer);
        state.store(ctx, editor_id);
    }
}

pub(super) fn editor_palette(visuals: &egui::Visuals, dark_variant: ui_theme::DarkVariant, light_variant: ui_theme::LightVariant) -> EditorPalette {
    EditorPalette::from(&ui_theme::Theme::from_visuals(visuals, dark_variant, light_variant).colors)
}

pub(super) fn editor_palette_from_ui(ui: &egui::Ui) -> EditorPalette {
    let (dv, lv) = read_theme_variants(ui);
    editor_palette(ui.visuals(), dv, lv)
}

/// 从光标位置查找所在 SQL 语句（以分号为界）
pub(super) fn find_statement_at_cursor(sql: &str, cursor_range: Option<egui::text::CCursorRange>) -> Option<String> {
    find_statement_at_cursor_for(sql, cursor_range, DatabaseKind::MySql)
}

pub(super) fn find_statement_at_cursor_for(
    sql: &str,
    cursor_range: Option<egui::text::CCursorRange>,
    database_kind: DatabaseKind,
) -> Option<String> {
    let range = cursor_range?;
    let char_idx = range.primary.index;
    find_statement_at_index_for(sql, char_idx, database_kind)
}

/// 根据字符索引查找其所在的 SQL 语句（以分号为界，正确处理引号和注释）
/// 一条语句在 SQL 中的字符区间。
struct StatementSpan {
    /// 语句起始（含前导注释/空白）
    start: usize,
    /// 语句结束（分号位置或文本末尾）
    end: usize,
    /// 第一个真正属于 SQL 的字符（跳过前导空白与注释）；纯注释语句为 None
    first_code: Option<usize>,
}

/// 扫描 SQL 得到每条语句的字符区间。
///
/// 正确处理单/双引号/反引号内的双写转义（`''`、`""`、`` `` ``）、反斜杠转义，
/// 以及 `--`/`//`/`#` 行注释与块注释。双写引号必须整体跳过，否则引号内的
/// 分号会被当成语句边界，导致「执行当前语句」把后续语句一起执行。
fn scan_statement_spans_for(sql: &str, database_kind: DatabaseKind) -> Vec<StatementSpan> {
    scan_statement_spans_impl(sql, database_kind)
}

fn scan_statement_spans_impl(sql: &str, database_kind: DatabaseKind) -> Vec<StatementSpan> {
    let chars: Vec<char> = sql.chars().collect();
    let len = chars.len();
    let mut spans = Vec::new();
    let mut start = 0usize;
    let mut first_code: Option<usize> = None;
    let mut i = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut in_bt = false;
    let mut in_lc = false;
    let mut in_bc = false;
    while i < len {
        let ch = chars[i];
        let next = chars.get(i + 1).copied().unwrap_or('\0');
        if in_lc {
            if ch == '\n' {
                in_lc = false;
            }
            i += 1;
            continue;
        }
        if in_bc {
            if ch == '*' && next == '/' {
                in_bc = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if in_sq {
            if ch == '\\' {
                i += 2;
                continue;
            }
            if ch == '\'' {
                if next == '\'' {
                    i += 2; // 双写引号：属于字符串内容
                    continue;
                }
                in_sq = false;
            }
            i += 1;
            continue;
        }
        if in_dq {
            if ch == '\\' {
                i += 2;
                continue;
            }
            if ch == '"' {
                if next == '"' {
                    i += 2;
                    continue;
                }
                in_dq = false;
            }
            i += 1;
            continue;
        }
        if in_bt {
            if ch == '`' {
                if next == '`' {
                    i += 2;
                    continue;
                }
                in_bt = false;
            }
            i += 1;
            continue;
        }
        // PostgreSQL 美元引号：整段跳过，避免函数体里的分号被当作语句边界
        if ch == '$'
            && matches!(database_kind, DatabaseKind::Postgres)
            && let Some((_, end)) = crate::sql_text::dollar_quoted_span_pub(&chars, i)
        {
            i = end;
            continue;
        }
        // 注释与字符串开始
        if ch == '-'
            && next == '-'
            && (!matches!(database_kind, DatabaseKind::MySql)
                || i + 2 >= len
                || matches!(chars[i + 2], ' ' | '\t' | '\n' | '\r'))
        {
            in_lc = true;
            i += 2;
            continue;
        }
        if ch == '/' && next == '/' {
            in_lc = true;
            i += 2;
            continue;
        }
        if ch == '#' && matches!(database_kind, DatabaseKind::MySql) {
            in_lc = true;
            i += 1;
            continue;
        }
        if ch == '/' && next == '*' {
            in_bc = true;
            i += 2;
            continue;
        }
        if ch == '\'' {
            in_sq = true;
            i += 1;
            continue;
        }
        if ch == '"' {
            in_dq = true;
            i += 1;
            continue;
        }
        if ch == '`' {
            in_bt = true;
            i += 1;
            continue;
        }
        if ch == ';' {
            spans.push(StatementSpan {
                start,
                end: i,
                first_code,
            });
            start = i + 1;
            first_code = None;
            i += 1;
            continue;
        }
        if first_code.is_none() && !matches!(ch, ' ' | '\t' | '\n' | '\r') {
            first_code = Some(i);
        }
        i += 1;
    }
    spans.push(StatementSpan {
        start,
        end: len,
        first_code,
    });
    spans
}

pub(super) fn find_statement_at_index(sql: &str, char_index: usize) -> Option<String> {
    find_statement_at_index_for(sql, char_index, DatabaseKind::MySql)
}

pub(super) fn find_statement_at_index_for(
    sql: &str,
    char_index: usize,
    database_kind: DatabaseKind,
) -> Option<String> {
    let chars: Vec<char> = sql.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let ci = char_index.min(chars.len());
    // 光标可能落在语句之间的空白/末尾空段上：优先返回包含光标的语句，
    // 否则退回到光标之前最后一条非空语句。
    let mut fallback: Option<String> = None;
    for span in scan_statement_spans_for(sql, database_kind) {
        let stmt: String = chars[span.start..span.end].iter().collect();
        let trimmed = stmt.trim();
        if trimmed.is_empty() {
            continue;
        }
        if ci >= span.start && ci <= span.end {
            return Some(trimmed.to_string());
        }
        fallback = Some(trimmed.to_string());
        if span.start > ci {
            break;
        }
    }
    fallback
}

/// 返回所有语句起始位置的字符索引（跳过前导注释和空白）
pub(super) fn find_all_statement_starts(sql: &str) -> Vec<usize> {
    scan_statement_spans_for(sql, DatabaseKind::MySql)
        .into_iter()
        .filter_map(|span| span.first_code)
        .collect()
}

/// 检测 DELIMITER 命令，返回新分隔符（若匹配）
pub(super) fn parse_delimiter_cmd(stmt: &str) -> Option<String> {
    let upper = stmt.to_uppercase();
    if upper.starts_with("DELIMITER")
        && (stmt.len() == 9 || stmt.as_bytes()[9] == b' ' || stmt.as_bytes()[9] == b'\t')
    {
        let new_d = stmt[9..].trim();
        if !new_d.is_empty() {
            return Some(new_d.to_string());
        }
    }
    None
}

pub(super) fn simple_format_sql(sql: &str) -> String {
    // 先尝试 DDL 格式化
    if let Some(ddl) = format_create_table_ddl(sql) {
        return ddl;
    }

    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let major_keywords = [
        "SELECT", "FROM", "WHERE", "GROUP BY", "ORDER BY", "HAVING",
        "LIMIT", "INSERT INTO", "VALUES", "UPDATE", "SET", "DELETE FROM",
        "CREATE TABLE", "ALTER TABLE", "DROP TABLE", "CREATE INDEX",
        "CREATE VIEW", "CREATE DATABASE", "USE", "PREPARE", "EXECUTE",
        "DEALLOCATE PREPARE",
    ];

    let clause_keywords = [
        "LEFT JOIN", "RIGHT JOIN", "INNER JOIN", "OUTER JOIN",
        "CROSS JOIN", "NATURAL JOIN", "JOIN", "ON", "AND", "OR",
        "UNION", "UNION ALL", "INTERSECT", "EXCEPT",
    ];

    /// 判断 `(` 后是否紧跟着 SELECT/WITH；是则返回配对 `)` 的位置。
    fn find_subquery_end(chars: &[char], open: usize) -> Option<usize> {
        let mut probe = open + 1;
        while probe < chars.len() && chars[probe].is_whitespace() {
            probe += 1;
        }
        let mut word = String::new();
        let mut cursor = probe;
        while cursor < chars.len()
            && (chars[cursor].is_ascii_alphabetic() || chars[cursor] == '_')
        {
            word.push(chars[cursor]);
            cursor += 1;
        }
        if !(word.eq_ignore_ascii_case("select") || word.eq_ignore_ascii_case("with")) {
            return None;
        }
        let mut depth = 1i32;
        let mut i = open + 1;
        let mut in_sq = false;
        let mut in_dq = false;
        let mut in_backtick = false;
        let mut line_comment = false;
        let mut block_comment = false;
        while i < chars.len() {
            let ch = chars[i];
            let next = chars.get(i + 1).copied();
            if line_comment {
                if ch == '\n' {
                    line_comment = false;
                }
                i += 1;
                continue;
            }
            if block_comment {
                if ch == '*' && next == Some('/') {
                    block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if in_sq {
                if ch == '\\' {
                    i += 2;
                    continue;
                }
                if ch == '\'' {
                    in_sq = false;
                }
                i += 1;
                continue;
            }
            if in_dq {
                if ch == '\\' {
                    i += 2;
                    continue;
                }
                if ch == '"' {
                    in_dq = false;
                }
                i += 1;
                continue;
            }
            if in_backtick {
                if ch == '`' {
                    in_backtick = false;
                }
                i += 1;
                continue;
            }
            match ch {
                '\'' => in_sq = true,
                '"' => in_dq = true,
                '`' => in_backtick = true,
                '-' if next == Some('-') => line_comment = true,
                '/' if next == Some('*') => block_comment = true,
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
            i += 1;
        }
        None
    }

    /// 递归格式化子查询，返回带括号的块；内部行用 \u{1} 标记，渲染时保留相对缩进。
    fn format_subquery_block(sql: &str) -> String {
        let formatted = simple_format_sql(sql.trim());
        let mut block = String::from("(");
        for line in formatted.lines() {
            block.push('\n');
            block.push('\u{1}');
            let content = line.strip_prefix('\u{1}').unwrap_or(line);
            if !content.is_empty() {
                block.push_str("  ");
                block.push_str(content);
            }
        }
        block.push('\n');
        block.push('\u{1}');
        block.push(')');
        block
    }

    /// 输出一段可能包含子查询块的内容；块内行保留自己的相对缩进。
    fn push_rendered_line(lines: &mut Vec<String>, text: &str, base_indent: usize) {
        let prefix = " ".repeat(base_indent);
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix('\u{1}') {
                if rest.trim().is_empty() {
                    lines.push(String::new());
                } else {
                    lines.push(format!("{prefix}{}", rest.trim_end()));
                }
            } else {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    lines.push(String::new());
                } else {
                    lines.push(format!("{prefix}{trimmed}"));
                }
            }
        }
    }

    // 第一步：分词（注释单独成 token，保留原始文本；记录是否位于行首）
    #[derive(Debug, Clone)]
    enum Token {
        Word(String),
        Whitespace,
        Comma,
        OpenParen,
        CloseParen,
        Semicolon,
        LineComment(String, bool),
        BlockComment(String, bool),
        BlankLine(usize),
        Subquery(String),
    }

    let mut tokens: Vec<Token> = Vec::new();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0;
    let mut at_line_start = true;
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();
        if ch == '-' && next == Some('-') {
            let mut comment = String::from("--");
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                comment.push(chars[i]);
                i += 1;
            }
            tokens.push(Token::LineComment(comment.trim_end().to_string(), at_line_start));
            at_line_start = false;
        } else if ch == '/' && next == Some('*') {
            let mut comment = String::from("/*");
            i += 2;
            while i < chars.len() {
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    comment.push('*');
                    comment.push('/');
                    i += 2;
                    break;
                }
                comment.push(chars[i]);
                i += 1;
            }
            tokens.push(Token::BlockComment(comment, at_line_start));
            at_line_start = false;
        } else if ch.is_whitespace() {
            let mut newlines = 0usize;
            while i < chars.len() && chars[i].is_whitespace() {
                if chars[i] == '\n' {
                    newlines += 1;
                }
                i += 1;
            }
            if newlines >= 2 {
                tokens.push(Token::BlankLine(newlines - 1));
            } else {
                tokens.push(Token::Whitespace);
            }
            if newlines > 0 {
                at_line_start = true;
            }
        } else if ch == ',' {
            tokens.push(Token::Comma);
            at_line_start = false;
            i += 1;
        } else if ch == '(' {
            if let Some(close) = find_subquery_end(&chars, i) {
                let inner: String = chars[i + 1..close].iter().collect();
                tokens.push(Token::Subquery(format_subquery_block(&inner)));
                i = close + 1;
                at_line_start = false;
            } else {
                tokens.push(Token::OpenParen);
                at_line_start = false;
                i += 1;
            }
        } else if ch == ')' {
            tokens.push(Token::CloseParen);
            at_line_start = false;
            i += 1;
        } else if ch == ';' {
            tokens.push(Token::Semicolon);
            at_line_start = false;
            i += 1;
        } else if ch == '\'' || ch == '"' || ch == '`' {
            let quote = ch;
            let mut s = String::new();
            s.push(ch);
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    s.push(chars[i]);
                    i += 1;
                    if i < chars.len() {
                        s.push(chars[i]);
                        i += 1;
                    }
                } else if chars[i] == quote {
                    s.push(chars[i]);
                    i += 1;
                    break;
                } else {
                    s.push(chars[i]);
                    i += 1;
                }
            }
            tokens.push(Token::Word(s));
            at_line_start = false;
        } else {
            let mut s = String::new();
            while i < chars.len()
                && !chars[i].is_whitespace()
                && chars[i] != ','
                && chars[i] != '('
                && chars[i] != ')'
                && chars[i] != ';'
                && chars[i] != '\''
                && chars[i] != '"'
                && chars[i] != '`'
                && !(chars[i] == '-' && chars.get(i + 1) == Some(&'-'))
                && !(chars[i] == '/' && chars.get(i + 1) == Some(&'*'))
            {
                s.push(chars[i]);
                i += 1;
            }
            tokens.push(Token::Word(s));
            at_line_start = false;
        }
    }

    /// 找到与 `open` 配对的右括号。
    fn find_matching_close(tokens: &[Token], open: usize) -> Option<usize> {
        let mut depth = 1i32;
        let mut index = open + 1;
        while index < tokens.len() {
            match &tokens[index] {
                Token::OpenParen => depth += 1,
                Token::CloseParen => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(index);
                    }
                }
                _ => {}
            }
            index += 1;
        }
        None
    }

    /// 把括号内 token 重新拼成 SQL 文本（用于 IN 列表）。
    fn tokens_to_sql_text(tokens: &[Token]) -> String {
        let mut output = String::new();
        for token in tokens {
            match token {
                Token::Word(word) => {
                    if !output.is_empty()
                        && !output.ends_with(' ')
                        && !output.ends_with('(')
                        && !output.ends_with(',')
                    {
                        output.push(' ');
                    }
                    output.push_str(word);
                }
                Token::Whitespace => {
                    if !output.is_empty() && !output.ends_with(' ') {
                        output.push(' ');
                    }
                }
                Token::Comma => output.push(','),
                Token::OpenParen => output.push('('),
                Token::CloseParen => output.push(')'),
                Token::Semicolon => output.push(';'),
                Token::LineComment(text, _) => {
                    output.push_str(text);
                    output.push('\n');
                }
                Token::BlockComment(text, _) => output.push_str(text),
                Token::BlankLine(_) => {}
                Token::Subquery(block) => output.push_str(block),
            }
        }
        output.trim().to_string()
    }

    /// 按顶层 OR/AND 拆分布尔条件；BETWEEN ... AND ... 里的 AND 不拆。
    fn split_boolean_terms(tokens: &[Token]) -> Vec<String> {
        let mut terms: Vec<String> = Vec::new();
        let mut current_start = 0usize;
        let mut depth = 0i32;
        let mut pending_operator: Option<String> = None;
        let mut index = 0usize;
        let mut between_pending = false;
        while index < tokens.len() {
            match &tokens[index] {
                Token::OpenParen => depth += 1,
                Token::CloseParen => depth = depth.saturating_sub(1),
                Token::Word(word) if depth == 0 => {
                    let upper = word.to_ascii_uppercase();
                    if upper == "BETWEEN" {
                        between_pending = true;
                    } else if upper == "AND" && between_pending {
                        between_pending = false;
                    } else if upper == "AND" || upper == "OR" {
                        let term = tokens_to_sql_text(&tokens[current_start..index]);
                        if !term.is_empty() {
                            let operator = pending_operator.take().unwrap_or_default();
                            terms.push(if operator.is_empty() {
                                term
                            } else {
                                format!("{operator} {term}")
                            });
                        }
                        pending_operator = Some(upper);
                        current_start = index + 1;
                    }
                }
                _ => {}
            }
            index += 1;
        }
        let term = tokens_to_sql_text(&tokens[current_start..]);
        if !term.is_empty() {
            let operator = pending_operator.unwrap_or_default();
            terms.push(if operator.is_empty() {
                term
            } else {
                format!("{operator} {term}")
            });
        }
        terms
    }

    /// 当前段最后一个词是否是 IN（`IN (` / `NOT IN (`）。
    fn content_ends_with_in(content: &[String]) -> bool {
        content
            .iter()
            .rev()
            .map(|item| item.trim())
            .find(|item| !item.is_empty())
            .is_some_and(|word| word.eq_ignore_ascii_case("in"))
    }

    // 第二步：识别关键词位置
    let is_keyword_match = |tokens: &[Token], start: usize, kw: &str| -> bool {
        let kw_parts: Vec<&str> = kw.split_whitespace().collect();
        let mut ti = start;
        for (ki, kw_part) in kw_parts.iter().enumerate() {
            while ti < tokens.len() && matches!(&tokens[ti], Token::Whitespace) {
                ti += 1;
            }
            if ti >= tokens.len() {
                return false;
            }
            match &tokens[ti] {
                Token::Word(w) if w.to_ascii_uppercase() == *kw_part => {
                    ti += 1;
                    if ki == kw_parts.len() - 1 {
                        if ti < tokens.len()
                            && !matches!(
                                &tokens[ti],
                                Token::Whitespace | Token::Comma | Token::Semicolon | Token::OpenParen | Token::CloseParen
                            )
                        {
                            return false;
                        }
                    }
                }
                _ => return false,
            }
        }
        true
    };

    // 第三步：按关键词分段，每个段 = [关键词] + 后续内容（直到下一个关键词）
    struct Segment {
        keyword: Option<String>,       // 段开头的关键词（None 表示开头无关键词的杂项）
        content: Vec<String>,          // 段内内容（不含关键词本身）
        blank_before: usize,           // 原文此处的空行数
    }

    let mut segments: Vec<Segment> = Vec::new();
    let mut current_segment = Segment { keyword: None, content: vec![], blank_before: 0 };
    let mut i = 0;
    let mut depth = 0i32;
    let mut pending_blank_lines = 0usize;
    // PREPARE ... FROM ... 里的 FROM 不是查询子句，整条语句不再切关键词
    let mut suppress_keywords = false;

    // 跳过前导空格
    while i < tokens.len() && matches!(&tokens[i], Token::Whitespace) {
        i += 1;
    }

    while i < tokens.len() {
        // 跳过空格
        while i < tokens.len() && matches!(&tokens[i], Token::Whitespace) {
            i += 1;
        }
        if i >= tokens.len() {
            break;
        }

        // 顶层长布尔条件 `( ... OR ... )`：按 OR/AND 拆行，括号保持块状
        if depth == 0
            && matches!(tokens[i], Token::OpenParen)
            && !content_ends_with_in(&current_segment.content)
            && {
                let last_word = current_segment
                    .content
                    .iter()
                    .rev()
                    .map(|item| item.trim())
                    .find(|item| !item.is_empty());
                last_word.is_none()
                    || last_word.is_some_and(|word| word.eq_ignore_ascii_case("not"))
            }
            && let Some(close) = find_matching_close(&tokens, i)
        {
            let inner_text = tokens_to_sql_text(&tokens[i + 1..close]);
            let terms = split_boolean_terms(&tokens[i + 1..close]);
            if terms.len() > 1 && inner_text.chars().count() > 60 {
                let mut block = String::from("(");
                for term in &terms {
                    block.push('\n');
                    block.push('\u{1}');
                    block.push_str("  ");
                    block.push_str(&term.replace('\n', "\n\u{1}  "));
                }
                block.push('\n');
                block.push('\u{1}');
                block.push(')');
                if current_segment
                    .content
                    .last()
                    .is_some_and(|last| last != " " && !last.ends_with('('))
                {
                    current_segment.content.push(" ".to_string());
                }
                current_segment.content.push(block);
                i = close + 1;
                continue;
            }
        }

        // IN (...) 长列表：按逗号拆行；短列表保持内联
        if depth == 0
            && matches!(tokens[i], Token::OpenParen)
            && content_ends_with_in(&current_segment.content)
            && let Some(close) = find_matching_close(&tokens, i)
        {
            let inner = tokens_to_sql_text(&tokens[i + 1..close]);
            let values = split_top_level_commas(&inner);
            if values.len() > 1 && inner.chars().count() > 50 {
                let mut block = String::from("(");
                for (index, value) in values.iter().enumerate() {
                    block.push('\n');
                    block.push('\u{1}');
                    block.push_str("  ");
                    block.push_str(value);
                    if index + 1 < values.len() {
                        block.push(',');
                    }
                }
                block.push('\n');
                block.push('\u{1}');
                block.push(')');
                if current_segment
                    .content
                    .last()
                    .is_some_and(|last| last != " " && !last.ends_with('('))
                {
                    current_segment.content.push(" ".to_string());
                }
                current_segment.content.push(block);
            } else {
                current_segment.content.push(" (".to_string());
                current_segment.content.push(values.join(", "));
                current_segment.content.push(")".to_string());
            }
            i = close + 1;
            continue;
        }

        // 检查关键词（括号内不切段，子查询保持在同一段里）
        let mut matched_kw: Option<String> = None;
        let mut kw_token_count = 0usize;
        if depth == 0 && !suppress_keywords {
            for kw in &major_keywords {
                if is_keyword_match(&tokens, i, kw) {
                    matched_kw = Some(kw.to_string());
                    kw_token_count = kw.split_whitespace().count();
                    break;
                }
            }
            if matched_kw.is_none() {
                for ck in &clause_keywords {
                    if is_keyword_match(&tokens, i, ck) {
                        matched_kw = Some(ck.to_string());
                        kw_token_count = ck.split_whitespace().count();
                        break;
                    }
                }
            }
        }

        if let Some(kw) = matched_kw {
            // 保存上一段
            if !current_segment.content.is_empty() || current_segment.keyword.is_some() {
                segments.push(std::mem::replace(
                    &mut current_segment,
                    Segment { keyword: None, content: vec![], blank_before: 0 },
                ));
            }
            let is_prepare = kw == "PREPARE";
            current_segment = Segment {
                keyword: Some(kw),
                content: vec![],
                blank_before: pending_blank_lines,
            };
            pending_blank_lines = 0;
            suppress_keywords = is_prepare;
            // 吞掉关键词 token
            for _ in 0..kw_token_count {
                while i < tokens.len() && matches!(&tokens[i], Token::Whitespace) {
                    i += 1;
                }
                if i < tokens.len() {
                    i += 1;
                }
            }
        } else {
            // 普通 token，加入当前段
            match &tokens[i] {
                Token::Whitespace => {
                    // 只有当前段已有内容时，才用空格分隔
                    if !current_segment.content.is_empty() {
                        current_segment.content.push(" ".to_string());
                    }
                    i += 1;
                }
                Token::Comma => {
                    current_segment.content.push(",".to_string());
                    i += 1;
                }
                Token::OpenParen => {
                    // `IN (` / `EXISTS (` 这类运算符后补一个空格；函数调用保持 `f(`
                    let needs_space = current_segment.content.last().is_some_and(|last| {
                        let word = last.trim();
                        !word.is_empty()
                            && word.chars().all(|item| item.is_ascii_alphabetic() || item == '_')
                            && matches!(
                                word.to_ascii_uppercase().as_str(),
                                "IN" | "EXISTS" | "NOT" | "ANY" | "ALL" | "SOME" | "AS"
                                    | "FROM" | "WHERE" | "JOIN" | "ON" | "AND" | "OR" | "BY"
                            )
                    });
                    if needs_space {
                        current_segment.content.push(" ".to_string());
                    }
                    current_segment.content.push("(".to_string());
                    depth += 1;
                    i += 1;
                }
                Token::CloseParen => {
                    current_segment.content.push(")".to_string());
                    depth = depth.saturating_sub(1);
                    i += 1;
                }
                Token::BlankLine(count) => {
                    pending_blank_lines = pending_blank_lines.max(*count);
                    i += 1;
                }
                Token::LineComment(text, standalone) if *standalone => {
                    // 原文的空行：段首交给渲染阶段，段中直接补进内容
                    if pending_blank_lines > 0 {
                        if current_segment.content.is_empty() {
                            current_segment.blank_before = pending_blank_lines;
                        } else {
                            for _ in 0..pending_blank_lines {
                                current_segment.content.push("\n".to_string());
                            }
                        }
                        pending_blank_lines = 0;
                    }
                    // 连续注释之间只保留一个换行，避免凭空多出空行
                    if !current_segment.content.is_empty()
                        && current_segment
                            .content
                            .last()
                            .is_some_and(|last| last != " " && !last.ends_with('\n'))
                    {
                        current_segment.content.push("\n".to_string());
                    }
                    current_segment.content.push(text.clone());
                    current_segment.content.push("\n".to_string());
                    i += 1;
                }
                Token::LineComment(text, _) => {
                    if !current_segment.content.is_empty()
                        && current_segment.content.last().is_some_and(|last| last != " ")
                    {
                        current_segment.content.push(" ".to_string());
                    }
                    current_segment.content.push(text.clone());
                    // 行注释吃掉本行剩余内容，后续 token 必须换行
                    current_segment.content.push("\n".to_string());
                    i += 1;
                }
                Token::BlockComment(text, standalone) if *standalone => {
                    if pending_blank_lines > 0 {
                        if current_segment.content.is_empty() {
                            current_segment.blank_before = pending_blank_lines;
                        } else {
                            for _ in 0..pending_blank_lines {
                                current_segment.content.push("\n".to_string());
                            }
                        }
                        pending_blank_lines = 0;
                    }
                    if !current_segment.content.is_empty()
                        && current_segment
                            .content
                            .last()
                            .is_some_and(|last| last != " " && !last.ends_with('\n'))
                    {
                        current_segment.content.push("\n".to_string());
                    }
                    current_segment.content.push(text.clone());
                    current_segment.content.push("\n".to_string());
                    i += 1;
                }
                Token::BlockComment(text, _) => {
                    if !current_segment.content.is_empty()
                        && current_segment.content.last().is_some_and(|last| last != " ")
                    {
                        current_segment.content.push(" ".to_string());
                    }
                    current_segment.content.push(text.clone());
                    i += 1;
                }
                Token::Subquery(block) => {
                    if current_segment.content.last().is_some_and(|last| {
                        last != " " && !last.ends_with('(') && !last.ends_with(',')
                    }) {
                        current_segment.content.push(" ".to_string());
                    }
                    current_segment.content.push(block.clone());
                    i += 1;
                }
                Token::Semicolon => {
                    current_segment.content.push(";".to_string());
                    if depth == 0
                        && (!current_segment.content.is_empty()
                            || current_segment.keyword.is_some())
                    {
                        segments.push(std::mem::replace(
                            &mut current_segment,
                            Segment { keyword: None, content: vec![], blank_before: 0 },
                        ));
                    }
                    suppress_keywords = false;
                    i += 1;
                }
                Token::Word(w) => {
                    if !current_segment.content.is_empty()
                        && !current_segment.content.last().map_or(true, |s| {
                            s == " " || s.ends_with('(') || s.ends_with(',')
                        })
                    {
                        current_segment.content.push(" ".to_string());
                    }
                    current_segment.content.push(w.clone());
                    i += 1;
                }
            }
        }
    }
    // 保存最后一段
    if !current_segment.content.is_empty() || current_segment.keyword.is_some() {
        segments.push(current_segment);
    }

    /// 按顶层逗号拆分（忽略括号、字符串与注释内的逗号）。
    fn split_top_level_commas(text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let mut parts: Vec<String> = Vec::new();
        let mut current = String::new();
        let mut i = 0usize;
        let mut depth = 0i32;
        let mut quote: Option<char> = None;
        let mut line_comment = false;
        let mut block_comment = false;
        while i < chars.len() {
            let ch = chars[i];
            let next = chars.get(i + 1).copied();
            if line_comment {
                current.push(ch);
                if ch == '\n' {
                    line_comment = false;
                }
                i += 1;
                continue;
            }
            if block_comment {
                current.push(ch);
                if ch == '*' && next == Some('/') {
                    current.push('/');
                    i += 2;
                    block_comment = false;
                } else {
                    i += 1;
                }
                continue;
            }
            if let Some(active) = quote {
                current.push(ch);
                if ch == '\\' {
                    if let Some(escaped) = next {
                        current.push(escaped);
                        i += 2;
                    } else {
                        i += 1;
                    }
                    continue;
                }
                if ch == active {
                    quote = None;
                }
                i += 1;
                continue;
            }
            match ch {
                '\'' | '"' | '`' => {
                    quote = Some(ch);
                    current.push(ch);
                    i += 1;
                }
                '-' if next == Some('-') => {
                    line_comment = true;
                    current.push('-');
                    current.push('-');
                    i += 2;
                }
                '/' if next == Some('*') => {
                    block_comment = true;
                    current.push('/');
                    current.push('*');
                    i += 2;
                }
                '(' => {
                    depth += 1;
                    current.push(ch);
                    i += 1;
                }
                ')' => {
                    depth = depth.saturating_sub(1);
                    current.push(ch);
                    i += 1;
                }
                ',' if depth == 0 => {
                    let part = current.trim().to_string();
                    if !part.is_empty() {
                        parts.push(part);
                    }
                    current.clear();
                    i += 1;
                }
                _ => {
                    current.push(ch);
                    i += 1;
                }
            }
        }
        let tail = current.trim().to_string();
        if !tail.is_empty() {
            parts.push(tail);
        }
        parts
    }

    /// 找到行内 `--` 注释起点（忽略引号内的 `--`）。
    fn line_comment_start(line: &str) -> Option<usize> {
        let chars: Vec<char> = line.chars().collect();
        let mut quote: Option<char> = None;
        let mut i = 0usize;
        while i < chars.len() {
            let ch = chars[i];
            if let Some(active) = quote {
                if ch == '\\' {
                    i += 2;
                    continue;
                }
                if ch == active {
                    quote = None;
                }
                i += 1;
                continue;
            }
            match ch {
                '\'' | '"' | '`' => quote = Some(ch),
                '-' if chars.get(i + 1) == Some(&'-') => return Some(i),
                _ => {}
            }
            i += 1;
        }
        None
    }

    /// 列尾补逗号；若最后一行是行注释，则插在注释前，避免注释吞掉逗号。
    fn column_with_comma(column: &str) -> String {
        let trimmed = column.trim_end();
        if let Some(last_line) = trimmed.rsplit('\n').next()
            && let Some(position) = line_comment_start(last_line)
        {
            let offset = trimmed.len() - last_line.len() + position;
            let mut output = trimmed.to_string();
            output.insert(offset, ',');
            return output;
        }
        format!("{trimmed},")
    }

    // 第四步：生成格式化文本
    let mut lines: Vec<String> = Vec::new();

    for seg in &segments {
        let content_str = seg.content.join("").trim().to_string();
        if seg.keyword.is_none() && content_str.is_empty() {
            continue;
        }
        if seg.blank_before > 0 && !lines.is_empty() {
            for _ in 0..seg.blank_before {
                lines.push(String::new());
            }
        }
        if let Some(kw) = &seg.keyword {
            // SELECT 字段列表：多列时按顶层逗号拆行，避免压成一长条
            if kw == "SELECT" && !content_str.is_empty() {
                let (head, body) = if content_str
                    .get(..9)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("distinct "))
                {
                    ("SELECT DISTINCT", content_str[9..].trim_start())
                } else {
                    ("SELECT", content_str.as_str())
                };
                let columns = split_top_level_commas(body);
                if columns.len() > 1 {
                    lines.push(head.to_string());
                    let last = columns.len() - 1;
                    for (index, column) in columns.iter().enumerate() {
                        let text = if index == last {
                            column.clone()
                        } else {
                            column_with_comma(column)
                        };
                        push_rendered_line(&mut lines, &text, 2);
                    }
                    continue;
                }
            }
            // 主子句顶格，续行（AND/OR/ON/JOIN/UNION 等）缩进 2 格
            let flush_left = major_keywords.iter().any(|item| item == kw)
                || matches!(kw.as_str(), "UNION" | "UNION ALL" | "INTERSECT" | "EXCEPT");
            let line = if content_str.is_empty() {
                kw.to_string()
            } else {
                format!("{} {}", kw, content_str).trim_end().to_string()
            };
            push_rendered_line(&mut lines, &line, if flush_left { 0 } else { 2 });
        } else {
            push_rendered_line(&mut lines, &content_str, 0);
        }
    }

    // 后处理：如果某行只有分号，合并到上一行
    let mut result: Vec<String> = Vec::new();
    for line in lines {
        let trimmed_line = line.trim();
        if trimmed_line == ";" && !result.is_empty() {
            let last = result.last_mut().unwrap();
            last.push(';');
        } else {
            result.push(line);
        }
    }

    result.join("\n")
}

/// Mongo shell 风格的对象 key：合法标识符不补引号。
fn mongo_key(key: &str) -> String {
    let mut chars = key.chars();
    let valid_first = chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_' || ch == '$');
    if valid_first && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$') {
        key.to_string()
    } else {
        serde_json::to_string(key).unwrap_or_else(|_| format!("\"{key}\""))
    }
}

fn render_mongo_compact(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            if map.is_empty() {
                "{}".to_string()
            } else {
                let parts: Vec<String> = map
                    .iter()
                    .map(|(key, value)| {
                        format!("{}: {}", mongo_key(key), render_mongo_compact(value))
                    })
                    .collect();
                format!("{{ {} }}", parts.join(", "))
            }
        }
        serde_json::Value::Array(items) => {
            if items.is_empty() {
                "[]".to_string()
            } else {
                let parts: Vec<String> = items.iter().map(render_mongo_compact).collect();
                format!("[{}]", parts.join(", "))
            }
        }
        _ => serde_json::to_string(value).unwrap_or_default(),
    }
}

/// Mongo 参数格式化：短对象/数组内联，长的按 2 空格递归展开。
fn render_mongo_json(value: &serde_json::Value, indent: usize) -> String {
    let compact = render_mongo_compact(value);
    if compact.chars().count() <= 60 {
        return compact;
    }
    match value {
        serde_json::Value::Object(map) if !map.is_empty() => {
            let mut output = String::from("{");
            for (index, (key, value)) in map.iter().enumerate() {
                output.push('\n');
                output.push_str(&" ".repeat(indent + 2));
                output.push_str(&mongo_key(key));
                output.push_str(": ");
                output.push_str(&render_mongo_json(value, indent + 2));
                if index + 1 < map.len() {
                    output.push(',');
                }
            }
            output.push('\n');
            output.push_str(&" ".repeat(indent));
            output.push('}');
            output
        }
        serde_json::Value::Array(items) if !items.is_empty() => {
            let mut output = String::from("[");
            for (index, value) in items.iter().enumerate() {
                output.push('\n');
                output.push_str(&" ".repeat(indent + 2));
                output.push_str(&render_mongo_json(value, indent + 2));
                if index + 1 < items.len() {
                    output.push(',');
                }
            }
            output.push('\n');
            output.push_str(&" ".repeat(indent));
            output.push(']');
            output
        }
        _ => compact,
    }
}

pub(super) fn format_mongo_command(cmd: &str) -> String {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    fn format_mongo_impl(cmd: &str) -> String {
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            return String::new();
        }

        // Find the first '(' to split prefix and chain
        let first_paren = match trimmed.find('(') {
            Some(p) => p,
            None => return trimmed.to_string(),
        };

        let prefix = trimmed[..first_paren].trim();
        let chain = &trimmed[first_paren..];

        // Parse method chain: vec of (name, args_with_parens)
        fn parse_chain_methods(s: &str) -> Vec<(String, &str)> {
            let bytes = s.as_bytes();
            let mut methods = Vec::new();
            let mut i = 0usize;
            let mut depth = 0i32;
            let mut in_sq = false;
            let mut in_dq = false;
            let mut method_start = 0usize;

            while i < bytes.len() {
                let b = bytes[i];
                if in_sq {
                    if b == b'\'' && (i == 0 || bytes[i - 1] != b'\\') { in_sq = false; }
                    i += 1; continue;
                }
                if in_dq {
                    if b == b'"' && (i == 0 || bytes[i - 1] != b'\\') { in_dq = false; }
                    i += 1; continue;
                }
                match b {
                    b'\'' => { in_sq = true; i += 1; }
                    b'"' => { in_dq = true; i += 1; }
                    b'(' if depth == 0 => {
                        depth = 1;
                        method_start = i;
                        i += 1;
                    }
                    b'(' => { depth += 1; i += 1; }
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            let args = &s[method_start..=i];
                            // Extract method name from before method_start
                            let before = &s[..method_start];
                            let name = before.rsplit('.').next().unwrap_or("").trim();
                            methods.push((name.to_string(), args));
                            i += 1;
                            // Skip optional . before next method
                            if i < bytes.len() && bytes[i] == b'.' { i += 1; }
                            // Remove consumed prefix
                            // (we use indices, so just continue)
                        } else {
                            i += 1;
                        }
                    }
                    _ => i += 1,
                }
            }
            methods
        }

        let methods = parse_chain_methods(chain);

        if methods.is_empty() {
            return trimmed.to_string();
        }

        // Format each method
        let mut formatted_methods: Vec<String> = Vec::new();
        for (name, args_with_parens) in &methods {
            let inner = &args_with_parens[1..args_with_parens.len() - 1]; // strip ( )
            let trimmed_inner = inner.trim();

            if trimmed_inner.is_empty() {
                formatted_methods.push(format!("{}()", name));
            } else {
                let json = normalize_mongo_to_json(trimmed_inner);
                match serde_json::from_str::<serde_json::Value>(&json) {
                    Ok(val) => {
                        let pretty = render_mongo_json(&val, 0);
                        formatted_methods.push(format!("{}({})", name, pretty));
                    }
                    Err(_) => {
                        formatted_methods.push(format!("{}({})", name, trimmed_inner));
                    }
                }
            }
        }

        if formatted_methods.len() == 1 {
            return format!("{}{}", prefix, formatted_methods[0]);
        }

        // Chain: first method inline, rest indented
        let first = &formatted_methods[0];
        let has_newline = first.contains('\n');
        let mut result = format!("{}{}", prefix, first);

        for m in formatted_methods.iter().skip(1) {
            let m_has_nl = m.contains('\n');
            if has_newline || m_has_nl {
                // 链式方法整体缩进 2 格，方法参数内部的后续行同步缩进
                let indented = m.replace('\n', "\n  ");
                result.push_str(&format!("\n  .{}", indented));
            } else {
                result.push_str(&format!(".{}", m));
            }
        }

        result
    }

    fn normalize_mongo_to_json(s: &str) -> String {
        let chars: Vec<char> = s.chars().collect();
        let len = chars.len();
        let mut out = String::with_capacity(len + 32);
        let mut i = 0;
        let mut in_sq = false;
        let mut in_dq = false;

        while i < len {
            let c = chars[i];
            if in_sq {
                if c == '\\' && i + 1 < len {
                    out.push('\\');
                    out.push(chars[i + 1]);
                    i += 2;
                } else if c == '\'' {
                    out.push('"');
                    in_sq = false;
                    i += 1;
                } else {
                    if c == '"' { out.push('\\'); }
                    out.push(c);
                    i += 1;
                }
                continue;
            }
            if in_dq {
                out.push(c);
                if c == '\\' && i + 1 < len { out.push(chars[i + 1]); i += 2; }
                else if c == '"' { in_dq = false; i += 1; }
                else { i += 1; }
                continue;
            }

            let rest: String = chars[i..].iter().collect();

            if c == '\'' { out.push('"'); in_sq = true; i += 1; continue; }
            if c == '"' { out.push('"'); in_dq = true; i += 1; continue; }

            let special = ["ObjectId(", "ISODate(", "NumberLong(", "NumberInt(", "Timestamp("];
            let mut replaced = false;
            for st in &special {
                if rest.starts_with(st) {
                    let after = &rest[st.len()..];
                    if let Some(end) = find_matching_paren_char(after) {
                        let inner = &after[..end];
                        let content = inner.trim();
                        match *st {
                            "ObjectId(" => { out.push_str(&format!("\"{}\"", content.trim_matches('"'))); }
                            "ISODate(" => { out.push_str(&format!("\"{}\"", content.trim_matches('"'))); }
                            _ => { out.push_str(content.trim_matches('"')); }
                        }
                        i += st.len() + end + 1;
                        replaced = true;
                        break;
                    }
                }
            }
            if replaced { continue; }

            if c == '$' || c.is_ascii_alphabetic() || c == '_' {
                let mut word = String::new();
                let mut j = i;
                while j < len && (chars[j].is_ascii_alphanumeric() || chars[j] == '_' || chars[j] == '$') {
                    word.push(chars[j]);
                    j += 1;
                }
                if word == "true" || word == "false" || word == "null" || word == "undefined" {
                    if word == "undefined" { out.push_str("null"); } else { out.push_str(&word); }
                    i = j;
                } else {
                    // 跳过空白后如果紧跟冒号，说明是对象的 key（包括 $sum/$cond 这类操作符）
                    let mut look = j;
                    while look < len && chars[look].is_whitespace() {
                        look += 1;
                    }
                    if look < len && chars[look] == ':' {
                        out.push('"');
                        out.push_str(&word);
                        out.push('"');
                    } else {
                        out.push_str(&word);
                    }
                    i = j;
                }
                continue;
            }

            out.push(c);
            i += 1;
        }

        out
    }

    fn find_matching_paren_char(s: &str) -> Option<usize> {
        let mut depth = 0i32;
        let mut in_sq = false;
        let mut in_dq = false;
        for (i, c) in s.chars().enumerate() {
            if in_sq { if c == '\'' { in_sq = false; } continue; }
            if in_dq { if c == '"' { in_dq = false; } continue; }
            match c {
                '\'' => in_sq = true,
                '"' => in_dq = true,
                '(' => depth += 1,
                ')' => { if depth == 0 { return Some(i); } depth -= 1; }
                _ => {}
            }
        }
        None
    }

    fn split_mongo_statements(text: &str) -> Vec<(String, bool, usize)> {
        let chars: Vec<char> = text.chars().collect();
        let mut statements = Vec::new();
        let mut i = 0usize;
        let mut start = 0usize;
        let mut depth = 0i32;
        let mut in_sq = false;
        let mut in_dq = false;
        let mut in_line_comment = false;
        let mut in_block_comment = false;
        let mut newlines_before = 0usize;
        while i < chars.len() {
            let ch = chars[i];
            let next = chars.get(i + 1).copied();
            if in_line_comment {
                if ch == '\n' {
                    in_line_comment = false;
                }
                i += 1;
                continue;
            }
            if in_block_comment {
                if ch == '*' && next == Some('/') {
                    in_block_comment = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if in_sq {
                if ch == '\\' {
                    i += 2;
                    continue;
                }
                if ch == '\'' {
                    in_sq = false;
                }
                i += 1;
                continue;
            }
            if in_dq {
                if ch == '\\' {
                    i += 2;
                    continue;
                }
                if ch == '"' {
                    in_dq = false;
                }
                i += 1;
                continue;
            }
            match ch {
                '\'' => {
                    in_sq = true;
                    i += 1;
                }
                '"' => {
                    in_dq = true;
                    i += 1;
                }
                '/' if next == Some('/') => {
                    in_line_comment = true;
                    i += 2;
                }
                '/' if next == Some('*') => {
                    in_block_comment = true;
                    i += 2;
                }
                '(' | '{' | '[' => {
                    depth += 1;
                    i += 1;
                }
                ')' | '}' | ']' => {
                    depth = depth.saturating_sub(1);
                    i += 1;
                }
                ';' if depth == 0 => {
                    let statement = chars[start..i]
                        .iter()
                        .collect::<String>()
                        .trim()
                        .to_string();
                    if !statement.is_empty() {
                        statements.push((statement, true, newlines_before));
                    }
                    i += 1;
                    let mut count = 0usize;
                    while i < chars.len() && chars[i].is_whitespace() {
                        if chars[i] == '\n' {
                            count += 1;
                        }
                        i += 1;
                    }
                    newlines_before = count;
                    start = i;
                }
                _ => {
                    i += 1;
                }
            }
        }
        let tail = chars[start..].iter().collect::<String>().trim().to_string();
        if !tail.is_empty() {
            statements.push((tail, false, newlines_before));
        }
        statements
    }

    let statements = split_mongo_statements(cmd);
    let mut output = String::new();
    for (index, (statement, semicolon, newlines_before)) in statements.into_iter().enumerate() {
        if index > 0 {
            output.push_str(&"\n".repeat(newlines_before.max(1)));
        }
        output.push_str(format_mongo_impl(&statement).trim_end());
        if semicolon {
            output.push(';');
        }
    }
    output
}

pub(super) fn toggle_sql_line_comment(
    sql: &mut String,
    cursor_range: &mut Option<egui::text::CCursorRange>,
    comment_prefix: &str,
) {
    toggle_sql_line_comment_inner(sql, cursor_range, comment_prefix);
}

pub(super) fn toggle_sql_line_comment_inner(
    sql: &mut String,
    cursor_range: &mut Option<egui::text::CCursorRange>,
    comment_prefix: &str,
) {
    let text = sql.clone(); // clone to avoid borrow issues
    let (sel_start, sel_end) = cursor_range
        .as_ref()
        .and_then(|r| {
            if r.is_empty() {
                None
            } else {
                let a = r.primary.index;
                let b = r.secondary.index;
                Some((a.min(b), a.max(b)))
            }
        })
        .unwrap_or_else(|| {
            // 没有选区时只用光标所在行
            let cursor = cursor_range
                .as_ref()
                .map(|r| r.primary.index)
                .unwrap_or(0)
                .min(text.chars().count());
            (cursor, cursor)
        });

    // 将字符索引转为字节索引（CCursor.index 是字符索引，str 切片需要字节索引）
    let char_to_byte = |char_idx: usize| -> usize {
        text.char_indices()
            .nth(char_idx)
            .map(|(pos, _)| pos)
            .unwrap_or(text.len())
    };
    let sel_start_byte = char_to_byte(sel_start);
    let sel_end_byte = char_to_byte(sel_end);

    // 找到选区覆盖的所有行
    let first_line_start = text[..sel_start_byte].rfind('\n').map(|p| p + 1).unwrap_or(0);
    let last_line_end = text[sel_end_byte..]
        .find('\n')
        .map(|p| sel_end_byte + p)
        .unwrap_or(text.len());

    // 选区最后字符正好是 \n 时不用扩展
    let lines_text = &text[first_line_start..last_line_end];
    let lines: Vec<&str> = lines_text.split('\n').collect();
    if lines.is_empty() {
        return;
    }

    // 判断整体方向：如果没有已注释的行就先注释，否则全注释（与 VSCode 行为一致）
    let _first_line = lines[0];
    let bare_prefix = comment_prefix.trim_end();
    // 使用更直观的判断：如果所有非空行都已注释则取消注释，否则注释
    let any_uncommented = lines
        .iter()
        .any(|l| !l.is_empty() && !l.starts_with(bare_prefix));

    let mut new_lines: Vec<String> = Vec::with_capacity(lines.len());
    let mut cursor_delta: isize = 0;
    let prefix_len = comment_prefix.chars().count() as isize;
    for line in &lines {
        if line.is_empty() {
            new_lines.push((*line).to_string());
            continue;
        }
        if any_uncommented {
            // 注释
            new_lines.push(format!("{}{}", comment_prefix, line));
            cursor_delta += prefix_len;
        } else {
            // 取消注释
            let rest = line.strip_prefix(comment_prefix).or_else(|| line.strip_prefix(bare_prefix)).unwrap_or(line);
            new_lines.push(rest.to_string());
            cursor_delta -= prefix_len;
        }
    }

    // 重建 sql
    let new_block = new_lines.join("\n");
    *sql = format!("{}{}{}", &text[..first_line_start], new_block, &text[last_line_end..]);

    // 调整光标
    if let Some(r) = cursor_range {
        r.primary.index = (sel_start as isize + cursor_delta).max(0) as usize;
        r.secondary.index = (sel_end as isize + cursor_delta).max(0) as usize;
    }
}

/// Find the single character-based edit between old and new strings.
/// Returns (delete_start_char, delete_end_char, inserted_text) or None if no change.
/// All indices are character-based (matching CCursor.index), not byte-based.
pub(super) fn find_edit(old: &str, new: &str) -> Option<(usize, usize, String)> {
    find_edit_with_cursor(old, new, None)
}

/// Detect the edit between `old` and `new` text.
/// `old_cursor` is the primary cursor position in `old` text (byte index).
/// When the global diff is ambiguous (e.g. inserting a char that matches
/// a neighbor), the cursor position disambiguates where the edit happened.
pub(super) fn find_edit_with_cursor(
    old: &str,
    new: &str,
    old_cursor: Option<usize>,
) -> Option<(usize, usize, String)> {
    let old_chars: Vec<char> = old.chars().collect();
    let new_chars: Vec<char> = new.chars().collect();

    let prefix = old_chars.iter()
        .zip(new_chars.iter())
        .take_while(|(a, b)| a == b)
        .count();

    // Compute suffix from the parts AFTER the prefix, to avoid the suffix
    // overlapping with the prefix region (which can happen with pure insertions).
    let suffix = old_chars[prefix..].iter().rev()
        .zip(new_chars[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();

    let delete_start = prefix;
    let delete_end = old_chars.len().saturating_sub(suffix);
    let new_end = new_chars.len().saturating_sub(suffix);

    let inserted: String = new_chars[prefix..new_end].iter().collect();

    if delete_start == delete_end && inserted.is_empty() {
        return None;
    }

    // When the global diff is ambiguous (inserted text overlaps with existing
    // text), the suffix match "drifts" the edit location away from where the
    // user actually typed. Use the cursor position to pin the edit location.
    if let Some(cursor) = old_cursor {
        let c = cursor.min(old_chars.len());
        let len_delta = new_chars.len() as isize - old_chars.len() as isize;
        // Simple forward insert (no selection deleted): cursor moved right
        if delete_start == delete_end && len_delta > 0 && c + len_delta as usize <= new_chars.len() {
            let cursor_inserted: String = new_chars[c..c + len_delta as usize].iter().collect();
            // Verify: removing cursor_inserted at c from new yields old
            let mut verify: Vec<char> = new_chars.clone();
            verify.splice(c..c + len_delta as usize, std::iter::empty());
            if verify == old_chars {
                return Some((c, c, cursor_inserted));
            }
        }
    }

    Some((delete_start, delete_end, inserted))
}

/// Replicate an edit (made at the primary cursor) to all extra cursors.
/// Applies all edits simultaneously on the original `old_sql` character array
/// to handle overlapping edit regions correctly.
pub(super) fn replicate_edit_to_extra_cursors(
    old_sql: &str,
    current_sql: &mut String,
    old_primary_cursor: Option<egui::text::CCursorRange>,
    extra_cursors: &mut Vec<egui::text::CCursorRange>,
    del_start: usize,
    del_end: usize,
    inserted: &str,
) -> Option<egui::text::CCursorRange> {
    use egui::text::CCursor;

    let old_chars: Vec<char> = old_sql.chars().collect();
    let old_char_count = old_chars.len();

    // Determine what was deleted at the primary cursor.
    // Use find_edit's result (del_start..del_end) which correctly detects
    // the edit regardless of whether the primary cursor had a selection.
    // Fall back to cursor-selection if del_start..del_end is empty — this
    // handles the case where the cursor moved but text didn't change.
    let primary_del_start = del_start;
    let primary_del_end = del_end;
    let inserted_chars: Vec<char> = inserted.chars().collect();
    let new_len = inserted_chars.len();

    // Detect edit direction from the primary cursor position.
    // Backspace: deletion ends at the primary cursor (del_end == cursor)
    //   → extra cursors should delete BEFORE themselves
    // Delete:  deletion starts at the primary cursor (del_start == cursor)
    //   → extra cursors should delete AFTER themselves
    // 主光标是否有选区：有选区时 extra 无选区只删 1 个字符（不复制主光标的长选区删除），
    // 方向稳定为删前，避免随选区方向翻转；无选区时 extra 复制主光标的删除长度与方向，
    // 快速连续删除（一帧多个按键）时主光标删多个字符，extra 也同步删同样数量。
    let primary_has_selection = old_primary_cursor
        .map(|r| !r.is_empty())
        .unwrap_or(false);
    let primary_pos = old_primary_cursor
        .map(|r| r.primary.index)
        .unwrap_or(primary_del_start);
    let primary_del_len = primary_del_end - primary_del_start;
    let backward = if primary_has_selection {
        true
    } else {
        primary_del_end == primary_pos && inserted.is_empty()
    };

    // Collect all edit sites: (char_index, delete_end)
    let mut sites: Vec<(usize, usize)> = Vec::new();
    sites.push((primary_del_start, primary_del_end));

    for extra in extra_cursors.iter() {
        let p = extra.primary.index;
        let sel = extra.as_sorted_char_range();
        let (extra_del_start, extra_del_end) = if sel.start != sel.end {
            (sel.start, sel.end)
        } else if inserted.is_empty() {
            if primary_has_selection {
                // 主光标带选区（整段删除）：extra 无选区执行自己的键语义，只删 1 个字符，
                // 不复制主光标的删除长度——避免 extra 误删整段文字
                if backward {
                    (p.saturating_sub(1), p)
                } else {
                    (p, p + 1)
                }
            } else {
                // 主光标无选区纯删除：extra 复制主光标的删除长度，向同一方向同步删除。
                // 快速连续删除时主光标一帧删多个字符，extra 也删同样数量，避免"后面几排跟不上"
                if backward {
                    (p.saturating_sub(primary_del_len), p)
                } else {
                    (p, p + primary_del_len)
                }
            }
        } else {
            // 替换输入：extra 无选区仅插入不删除
            (p, p)
        };
        if extra_del_end <= old_char_count {
            sites.push((extra_del_start, extra_del_end));
        }
    }

    // Deduplicate overlapping sites: keep only unique start positions, sorted descending
    sites.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
    let mut seen = std::collections::HashSet::new();
    sites.retain(|(s, _)| seen.insert(*s));

    // Apply all edits to old_sql (right-to-left for index stability)
    let mut chars: Vec<char> = old_chars;
    for (s, e) in &sites {
        let start = *s;
        let count = e - s;
        let end = (start + count).min(chars.len());
        let count = end - start;
        chars.splice(start..start + count, inserted_chars.iter().cloned());
    }
    *current_sql = chars.into_iter().collect();

    // Compute new cursor positions using the same shift logic for ALL cursors.
    // Each site may have its own deletion length (extra cursors without a
    // selection delete 1 char, not the primary's selection length), and every
    // site inserts the same replicated input. Walk the ascending sites and
    // apply each site's delta to positions after it.
    // Sites are currently sorted descending by start; reverse to ascending.
    let sites_asc = {
        let mut v = sites.clone();
        v.reverse();
        v
    };

    let shift = |old_pos: usize| -> usize {
        let mut new_pos = old_pos as isize;
        for &(s, e) in &sites_asc {
            let site_old = e.saturating_sub(s);
            let site_new = new_len;
            if old_pos >= e {
                new_pos += site_new as isize - site_old as isize;
            } else if old_pos > s {
                new_pos = s as isize + site_new as isize;
            }
        }
        new_pos.max(0) as usize
    };

    // Update primary cursor
    let new_primary_range = old_primary_cursor.map(|r| {
        let pp = shift(r.primary.index);
        let sp = shift(r.secondary.index);
        egui::text::CCursorRange {
            primary: CCursor::new(pp),
            secondary: CCursor::new(sp),
            h_pos: r.h_pos,
        }
    });

    // Update extra cursor positions
    let mut new_extra: Vec<egui::text::CCursorRange> = Vec::with_capacity(extra_cursors.len());
    for extra in extra_cursors.iter() {
        let new_pos = shift(extra.primary.index);
        new_extra.push(egui::text::CCursorRange::one(CCursor::new(new_pos)));
    }
    *extra_cursors = new_extra;

    new_primary_range
}

pub(super) fn compact_query_preview(sql: &str) -> String {
    let compact = sql
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let compact = compact.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        tr!("空查询").into()
    } else {
        compact
    }
}

pub(super) fn render_editor_find_bar(
    ui: &mut egui::Ui,
    tab: &mut QueryTabState,
    colors: &ui_theme::ThemeColors,
    fonts: &ui_theme::FontSizes,
    display_text: Option<&str>,
) {
    let chrome = mac_ui_palette_from_ui(ui);
    let _frame_response = egui::Frame::new()
        .fill(chrome.search_bg)
        .stroke(Stroke::new(1.0, chrome.soft_border))
        .corner_radius(colors.radius_lg)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .outer_margin(egui::Margin::symmetric(0, 2))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                // 第一行：查找输入框 + 导航 + 开关 + 展开替换 + 关闭
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                    let te = TextEdit::singleline(&mut tab.find.find_text)
                        .hint_text(RichText::new(tr!("查找…")).color(ui.visuals().weak_text_color()))
                        .desired_width(180.0)
                        .frame(false);
                    let find_response = ui.add(te);
                    if tab.find.request_focus {
                        find_response.request_focus();
                        tab.find.request_focus = false;
                    }
                    if find_response.changed() {
                        if tab.find.use_regex {
                            tab.find.regex_pending = true;
                            tab.find.regex_debounce_frame = 0;
                        } else {
                            tab.find.recompute(display_text.unwrap_or(&tab.sql));
                        }
                    }
                    // Enter/Shift+Enter 导航（输入框内）
                    if find_response.lost_focus() && !tab.find.find_text.is_empty() {
                        if tab.find.use_regex && tab.find.regex_pending {
                            tab.find.recompute(display_text.unwrap_or(&tab.sql));
                            tab.find.regex_pending = false;
                        }
                        let shift = ui.input(|i| i.modifiers.shift);
                        if shift {
                            tab.find.prev();
                        } else {
                            tab.find.next();
                        }
                        find_response.request_focus();
                    }

                    let total = tab.find.matches.len();
                    if total > 0 {
                        ui.label(
                            RichText::new(format!("{}/{}", tab.find.current_index + 1, total))
                                .size(chrome.fonts.base)
                                .color(chrome.text),
                        );
                    } else if !tab.find.find_text.is_empty() && tab.find.error_message.is_empty() {
                        ui.label(
                            RichText::new(tr!("无匹配"))
                                .size(chrome.fonts.base)
                                .color(chrome.weak_text),
                        );
                    }

                    // 上一个
                    if ui
                        .add_enabled(total > 0, egui::Button::new("▲").min_size(egui::vec2(24.0, 20.0)))
                        .clicked()
                    {
                        tab.find.prev();
                    }
                    // 下一个
                    if ui
                        .add_enabled(total > 0, egui::Button::new("▼").min_size(egui::vec2(24.0, 20.0)))
                        .clicked()
                    {
                        tab.find.next();
                    }

                    ui.add_space(8.0);

                    // 大小写敏感开关
                    let case_on = tab.find.case_sensitive;
                    let ab_btn = if case_on {
                        let mut btn = egui::Button::new(RichText::new("Aa").size(chrome.fonts.base))
                            .min_size(egui::vec2(28.0, 20.0));
                        btn = btn.fill(chrome.accent_button_bg).stroke(Stroke::new(1.0, chrome.accent_button_stroke));
                        btn
                    } else {
                        egui::Button::new(RichText::new("Aa").size(chrome.fonts.base).color(chrome.weak_text))
                            .min_size(egui::vec2(28.0, 20.0))
                    };
                    if ui.add(ab_btn)
                        .on_hover_text(tr!("大小写敏感"))
                        .clicked()
                    {
                        tab.find.case_sensitive = !tab.find.case_sensitive;
                        tab.find.recompute(display_text.unwrap_or(&tab.sql));
                    }

                    // 正则开关
                    let re_on = tab.find.use_regex;
                    let re_btn = if re_on {
                        let mut btn = egui::Button::new(RichText::new(".*").size(chrome.fonts.base))
                            .min_size(egui::vec2(28.0, 20.0));
                        btn = btn.fill(chrome.accent_button_bg).stroke(Stroke::new(1.0, chrome.accent_button_stroke));
                        btn
                    } else {
                        egui::Button::new(RichText::new(".*").size(chrome.fonts.base).color(chrome.weak_text))
                            .min_size(egui::vec2(28.0, 20.0))
                    };
                    if ui.add(re_btn)
                        .on_hover_text(tr!("使用正则表达式"))
                        .clicked()
                    {
                        tab.find.use_regex = !tab.find.use_regex;
                        tab.find.recompute(display_text.unwrap_or(&tab.sql));
                    }

                    // 展开/收起替换
                    let repl_btn_label = if tab.find.show_replace { tr!("替换▲") } else { tr!("替换▼") };
                    if mini_button(ui, &repl_btn_label, mini_subtle_style(colors, fonts.sm)).clicked() {
                        tab.find.show_replace = !tab.find.show_replace;
                    }

                    // 关闭
                    if mini_button(ui, "✕", mini_subtle_style(colors, fonts.sm)).clicked() {
                        tab.find.open = false;
                        tab.find.find_text.clear();
                        tab.find.replace_text.clear();
                        tab.find.matches.clear();
                        tab.find.error_message.clear();
                        tab.find.show_replace = false;
                    }
                });

                // 正则错误
                if !tab.find.error_message.is_empty() {
                    ui.label(
                        RichText::new(tr!("正则错误: {}", tab.find.error_message))
                            .size(chrome.fonts.xs)
                            .color(chrome.danger),
                    );
                }

                // 第二行：替换
                if tab.find.show_replace {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                        let te = TextEdit::singleline(&mut tab.find.replace_text)
                            .hint_text(RichText::new(tr!("替换为…")).color(ui.visuals().weak_text_color()))
                            .desired_width(140.0)
                            .frame(false);
                        ui.add(te);
                        ui.add_space(4.0);

                        // 替换当前（折叠存在时匹配基于显示文本，禁用替换以防错位）
                        let replace_enabled = !tab.find.matches.is_empty() && display_text.is_none();
                        if ui
                            .add_enabled(replace_enabled, egui::Button::new(tr!("替换")).min_size(egui::vec2(40.0, 20.0)))
                            .clicked()
                        {
                            if let Some(new_sql) = tab.find.replace(&tab.sql) {
                                tab.sql = new_sql;
                                tab.find.recompute(&tab.sql);
                            }
                        }
                        // 全部替换
                        if ui
                            .add_enabled(replace_enabled, egui::Button::new(tr!("全部替换")).min_size(egui::vec2(56.0, 20.0)))
                            .clicked()
                        {
                            if let Some(new_sql) = tab.find.replace_all(&tab.sql) {
                                tab.sql = new_sql;
                                tab.find.recompute(&tab.sql);
                            }
                        }
                    });
                }
            });
        });
}

/// 将字节范围转换为 egui CCursorRange，用于滚动到查找匹配位置
pub(super) fn cursor_range_from_byte_range(
    text: &str,
    byte_start: usize,
    byte_end: usize,
) -> Option<egui::text::CCursorRange> {
    use egui::text::CCursorRange;
    use egui::epaint::text::cursor::CCursor;
    let char_start = text[..byte_start].chars().count();
    let char_end = text[..byte_end].chars().count();
    Some(CCursorRange::two(
        CCursor {
            index: char_start,
            prefer_next_row: false,
        },
        CCursor {
            index: char_end,
            prefer_next_row: true,
        },
    ))
}

pub(super) fn current_line_number(sql: &str, cursor_range: Option<egui::text::CCursorRange>) -> usize {
    let Some(range) = cursor_range else {
        return 1;
    };

    let cursor = range.primary.index.min(sql.chars().count());
    let mut line = 1;
    for (index, ch) in sql.chars().enumerate() {
        if index >= cursor {
            break;
        }
        if ch == '\n' {
            line += 1;
        }
    }
    line
}

#[cfg(test)]
mod highlight_tests {
    use super::*;
    use ui_theme::{DarkVariant, LightVariant};

    fn color_at(job: &egui::text::LayoutJob, needle: &str) -> Option<egui::Color32> {
        let start = job.text.find(needle)?;
        job.sections
            .iter()
            .find(|section| section.byte_range.contains(&start))
            .map(|section| section.format.color)
    }

    fn highlight(sql: &str, kind: DatabaseKind) -> egui::text::LayoutJob {
        sql_highlight_job_with_font_size(
            sql,
            &egui::Visuals::dark(),
            13.0,
            DarkVariant::Standard,
            LightVariant::Standard,
            Some(kind),
        )
    }

    #[test]
    fn line_comments_follow_dialect() {
        let palette = editor_palette(
            &egui::Visuals::dark(),
            DarkVariant::Standard,
            LightVariant::Standard,
        );
        let postgres = highlight("SELECT 1 --x\n", DatabaseKind::Postgres);
        assert_eq!(
            color_at(&postgres, "--x"),
            Some(palette.comment),
            "PostgreSQL 的 --x（无空格）也是注释"
        );
        let mysql = highlight("SELECT 1 --x\n", DatabaseKind::MySql);
        assert_ne!(
            color_at(&mysql, "--x"),
            Some(palette.comment),
            "MySQL 要求 -- 后跟空白才算注释"
        );
    }

    #[test]
    fn dollar_quotes_and_doubled_quotes_stay_one_string_token() {
        let palette = editor_palette(
            &egui::Visuals::dark(),
            DarkVariant::Standard,
            LightVariant::Standard,
        );
        let postgres = highlight("SELECT $$a'b$$;", DatabaseKind::Postgres);
        assert_eq!(color_at(&postgres, "$$a'b$$"), Some(palette.string));

        let doubled = highlight("SELECT 'It''s' FROM t", DatabaseKind::Postgres);
        let section = doubled
            .sections
            .iter()
            .find(|section| doubled.text[section.byte_range.clone()].contains("It''s"))
            .expect("应包含 'It''s' 片段");
        assert_eq!(section.format.color, palette.string);
        assert!(
            doubled.text[section.byte_range.clone()].contains("It''s"),
            "成对引号必须留在同一个字符串 token 内"
        );
    }

    #[test]
    fn backtick_and_backslash_follow_dialect() {
        let palette = editor_palette(
            &egui::Visuals::dark(),
            DarkVariant::Standard,
            LightVariant::Standard,
        );
        // MySQL：反引号标识符 + 反斜杠转义
        let mysql = highlight("SELECT `a``b` FROM t", DatabaseKind::MySql);
        assert_eq!(color_at(&mysql, "`a``b`"), Some(palette.string));
        // PG：反斜杠不转义，`\'` 处字符串应闭合
        let postgres = highlight("SELECT 'a\\' AS x", DatabaseKind::Postgres);
        assert_eq!(color_at(&postgres, "AS"), Some(palette.keyword));
    }
}
