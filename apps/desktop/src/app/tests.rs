use super::*;
use super::structure::*;
    use crate::sql_text::{apply_default_row_limit, is_query_statement};

    fn cur(ccursor: usize) -> egui::text::CCursor {
        egui::text::CCursor::new(ccursor)
    }

    fn one(ccursor: usize) -> egui::text::CCursorRange {
        egui::text::CCursorRange::one(cur(ccursor))
    }

    fn two(min: usize, max: usize) -> egui::text::CCursorRange {
        egui::text::CCursorRange::two(cur(min), cur(max))
    }

    fn repl(old: &str, primary: egui::text::CCursorRange, extras: Vec<usize>, del_start: usize, del_end: usize, inserted: &str)
        -> (String, Option<usize>, Vec<usize>)
    {
        let mut cur_sql = old.to_string();
        let mut extras_ranges: Vec<egui::text::CCursorRange> =
            extras.iter().map(|&p| one(p)).collect();
        let new_primary = replicate_edit_to_extra_cursors(
            old,
            &mut cur_sql,
            Some(primary),
            &mut extras_ranges,
            del_start,
            del_end,
            inserted,
        );
        let new_primary_idx = new_primary.map(|r| r.primary.index);
        let new_extras = extras_ranges.iter().map(|r| r.primary.index).collect();
        (cur_sql, new_primary_idx, new_extras)
    }

    #[test]
    fn table_select_all_is_blocked_when_text_edit_is_focused() {
        egui::__run_test_ctx(|ctx| {
            let id = egui::Id::new("table-select-all-test-edit");
            ctx.memory_mut(|memory| memory.request_focus(id));
            ctx.data_mut(|data| {
                data.insert_persisted(id, egui::widgets::text_edit::TextEditState::default());
            });
            assert!(!should_table_handle_select_all(ctx));
        });
    }

    #[test]
    fn table_select_all_is_allowed_without_text_edit_focus() {
        egui::__run_test_ctx(|ctx| {
            assert!(should_table_handle_select_all(ctx));
        });
    }

    // ── 快速删除：一帧内主光标删多个字符，extra 无选区应复制主光标的删除长度与方向 ──

    #[test]
    fn rapid_forward_delete_replicates_full_length() {
        // 主光标无选区在 pos 2，一帧 Delete 删 3 个字符 (2..5)="cde"；
        // extra 无选区在 pos 7，应同步删 3 个字符 (7..10)="hij"，而非固定只删 1 个
        let (sql, primary, extras) = repl("abcdefghij", one(2), vec![7], 2, 5, "");
        assert_eq!(sql, "abfg");
        assert_eq!(primary, Some(2));
        assert_eq!(extras, vec![4]);
    }

    #[test]
    fn rapid_backspace_replicates_full_length() {
        // 主光标无选区在 pos 5，一帧 Backspace 删 3 个字符 (2..5)="cde"；
        // extra 无选区在 pos 9，应同步删光标前 3 个字符 (6..9)="ghi"
        let (sql, primary, extras) = repl("abcdefghij", one(5), vec![9], 2, 5, "");
        assert_eq!(sql, "abfj");
        assert_eq!(primary, Some(2));
        assert_eq!(extras, vec![3]);
    }

    #[test]
    fn single_forward_delete_replicates_one_after() {
        // 单次 Delete：主光标 pos 2 删 1 字符 (2..3)='c'；extra 在 pos 7 应删光标后 1 个 'h'
        let (sql, primary, extras) = repl("abcdefghij", one(2), vec![7], 2, 3, "");
        assert_eq!(sql, "abdefgij");
        assert_eq!(primary, Some(2));
        assert_eq!(extras, vec![6]);
    }

    #[test]
    fn single_backspace_replicates_one_before() {
        // 单次 Backspace：主光标 pos 5 删 1 字符 (4..5)='e'；extra 在 pos 9 应删光标前 1 个 'i'
        let (sql, primary, extras) = repl("abcdefghij", one(5), vec![9], 4, 5, "");
        assert_eq!(sql, "abcdfghj");
        assert_eq!(primary, Some(4));
        assert_eq!(extras, vec![7]);
    }

    // ── 主光标带选区时：extra 无选区只删 1 个字符，不复制主光标的选区长度（C1 语义回归） ──

    #[test]
    fn primary_selection_extra_deletes_single_char() {
        // 主光标有选区 (2..5)="cde" 按 Backspace 删除整段；extra 无选区在 pos 7
        // 应只删光标前 1 个字符 'g'，不得误删 3 个字符
        let (sql, primary, extras) = repl("abcdefghij", two(2, 5), vec![7], 2, 5, "");
        assert_eq!(sql, "abfhij");
        assert_eq!(primary, Some(2));
        assert_eq!(extras, vec![3]);
    }

    #[test]
    fn replacement_extra_only_inserts() {
        // 替换输入：主光标 pos 2 插入 "XY"，extra 无选区在 pos 7 仅插入不删除。
        // 主插入在 index 2 后 → "abXYcdefghij"；extra 原在 'h' 前（old index 7），
        // 主插入后 'h' 移到 index 9，extra 在其前插入 → "abXYcdefgXYhij"
        let (sql, primary, extras) = repl("abcdefghij", one(2), vec![7], 2, 2, "XY");
        assert_eq!(sql, "abXYcdefgXYhij");
        assert_eq!(primary, Some(4));
        assert_eq!(extras, vec![11]);
    }

    #[test]
    fn build_index_ddl_mysql_fulltext() {
        let idx = PendingIndex {
            name: "ft".into(),
            columns: vec!["content".into()],
            unique: false,
            kind: "FULLTEXT".into(),
            method: String::new(),
        };
        let sql = build_index_ddl(DatabaseKind::MySql, &idx, "`articles`", &|c| format!("`{c}`"));
        assert_eq!(sql, "CREATE FULLTEXT INDEX `ft` ON `articles` (`content`)");
    }

    #[test]
    fn build_index_ddl_mysql_unique_hash() {
        let idx = PendingIndex {
            name: "u1".into(),
            columns: vec!["email".into()],
            unique: true,
            kind: "UNIQUE".into(),
            method: "HASH".into(),
        };
        let sql = build_index_ddl(DatabaseKind::MySql, &idx, "`users`", &|c| format!("`{c}`"));
        assert_eq!(sql, "CREATE UNIQUE INDEX `u1` ON `users` (`email`) USING HASH");
    }

    #[test]
    fn build_index_ddl_pg_unique_gin() {
        let idx = PendingIndex {
            name: "g".into(),
            columns: vec!["doc".into()],
            unique: true,
            kind: "UNIQUE".into(),
            method: "gin".into(),
        };
        let sql = build_index_ddl(DatabaseKind::Postgres, &idx, "\"public\".\"t\"", &|c| format!("\"{c}\""));
        assert_eq!(sql, "CREATE UNIQUE INDEX \"g\" ON \"public\".\"t\" USING gin (\"doc\")");
    }

    #[test]
    fn build_index_ddl_sqlite_unique() {
        let idx = PendingIndex {
            name: "u".into(),
            columns: vec!["a".into()],
            unique: true,
            kind: "UNIQUE".into(),
            method: String::new(),
        };
        let sql = build_index_ddl(DatabaseKind::Sqlite, &idx, "\"t\"", &|c| format!("\"{c}\""));
        assert_eq!(sql, "CREATE UNIQUE INDEX \"u\" ON \"t\" (\"a\")");
    }

    #[test]
    fn mongo_index_cmd_text_unique() {
        let idx = PendingIndex {
            name: "idx_content".into(),
            columns: vec!["content".into()],
            unique: true,
            kind: "text".into(),
            method: String::new(),
        };
        let sql = generate_mongo_index_cmd("articles", &[], &BTreeSet::new(), &[idx]);
        assert_eq!(sql, "db.articles.createIndex({\"content\": \"text\"}, {unique: true, name: \"idx_content\"});\n");
    }

    #[test]
    fn parse_mysql_fulltext_spatial() {
        let create_sql = "CREATE TABLE `articles` (\n  `id` int NOT NULL,\n  FULLTEXT KEY `ft` (`content`),\n  SPATIAL KEY `sp` (`geo`)\n) ENGINE=InnoDB;";
        let indexes = parse_indexes_from_create_sql(create_sql);
        assert_eq!(indexes.len(), 2);
        let ft = indexes.iter().find(|i| i.name == "ft").unwrap();
        assert_eq!(ft.kind, "FULLTEXT");
        assert!(!ft.unique);
        assert_eq!(ft.columns, vec!["content"]);
        let sp = indexes.iter().find(|i| i.name == "sp").unwrap();
        assert_eq!(sp.kind, "SPATIAL");
    }

    #[test]
    fn parse_mysql_unique_using() {
        let create_sql = "CREATE TABLE `users` (\n  `id` int,\n  UNIQUE KEY `uk_email` (`email`) USING BTREE\n) ENGINE=InnoDB;";
        let indexes = parse_indexes_from_create_sql(create_sql);
        let uk = indexes.iter().find(|i| i.name == "uk_email").unwrap();
        assert_eq!(uk.kind, "UNIQUE");
        assert!(uk.unique);
        assert_eq!(uk.method, "BTREE");
    }

    // ── 筛选输入框"点别处后文字仍蓝着"的复现与修复验证 ──
    // 应用全局把 surrender_focus_on 设为 Never（只有明确请求才交焦点），
    // 所以必须在此用与真实应用一致的策略模拟：第 1 帧点击输入框聚焦并注入
    // 全选选区；第 2 帧点击远处空白，观察焦点与选区是否变化。

    /// 返回 (点击后是否仍持有焦点, 是否仍残留非空选区)
    fn simulate_filter_box_outside_click(
        apply_helper: bool,
        inside_rect: Option<egui::Rect>,
    ) -> (bool, bool) {
        let ctx = egui::Context::default();
        ctx.memory_mut(|mem| {
            mem.options.input_options.surrender_focus_on = egui::SurrenderFocusOn::Never;
        });
        ctx.set_fonts(egui::FontDefinitions::default());
        let id = egui::Id::new("filter-box-blur-test");
        let mut text = "abc".to_owned();

        let click = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        let raw = |time: f64, events: Vec<egui::Event>| egui::RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events,
            ..Default::default()
        };
        let draw = |ctx: &egui::Context, text: &mut String| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let resp = ui.add_sized(
                    [200.0, 22.0],
                    egui::TextEdit::singleline(text).id(id).hint_text(""),
                );
                resp.request_focus();
                resp
            })
        };

        // 第 1 帧：点击输入框，请求聚焦
        let field_center = egui::pos2(100.0, 19.0);
        let _ = ctx.run(
            raw(
                1.0,
                vec![
                    egui::Event::PointerMoved(field_center),
                    click(field_center, true),
                    click(field_center, false),
                ],
            ),
            |ctx| {
                draw(ctx, &mut text);
            },
        );
        // 注入"全选"选区（模拟用户选中框中全部文字）
        {
            let mut st = egui::TextEdit::load_state(&ctx, id).expect("聚焦后应有 TextEdit 状态");
            st.cursor.set_char_range(Some(two(0, 3)));
            st.store(&ctx, id);
        }
        // 第 2 帧：点击远处空白（Never 策略下默认不会交出焦点）
        let away = egui::pos2(600.0, 400.0);
        let _ = ctx.run(
            raw(
                2.0,
                vec![
                    egui::Event::PointerMoved(away),
                    click(away, true),
                    click(away, false),
                ],
            ),
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let resp = ui.add_sized(
                        [200.0, 22.0],
                        egui::TextEdit::singleline(&mut text).id(id).hint_text(""),
                    );
                    if apply_helper {
                        release_text_edit_on_outside_click(ui, &resp, inside_rect);
                    }
                });
            },
        );
        let still_focused = ctx.memory(|m| m.has_focus(id));
        let selection_lingers = egui::TextEdit::load_state(&ctx, id)
            .map(|s| s.cursor.char_range().is_some_and(|r| !r.is_empty()))
            .unwrap_or(false);
        (still_focused, selection_lingers)
    }

    #[test]
    fn filter_box_keeps_focus_and_selection_on_outside_click_without_helper() {
        // 对照组：复现 bug —— Never 策略下点外部既不交焦点也不丢选区
        let (still_focused, lingers) = simulate_filter_box_outside_click(false, None);
        assert!(still_focused, "对照组：点击外部后应仍持有焦点（复现现状）");
        assert!(lingers, "对照组：点击外部后应仍残留选区（复现现状）");
    }

    #[test]
    fn filter_box_releases_focus_and_selection_on_outside_click_with_helper() {
        // 修复组：release_text_edit_on_outside_click 主动交出焦点并取消选区
        let (still_focused, lingers) = simulate_filter_box_outside_click(true, None);
        assert!(!still_focused, "点击外部后输入框应交出焦点");
        assert!(!lingers, "点击外部后不再残留选区高亮");
    }

    #[test]
    fn filter_box_keeps_focus_when_click_inside_exclusion_rect() {
        // SQL 编辑器场景：inside_rect 覆盖点击位置（相当于点中行号/滚动条区域）
        // 时不应视为"外部"——不交焦点、不清选区
        let away = egui::Rect::from_min_max(egui::pos2(500.0, 300.0), egui::pos2(700.0, 500.0));
        let (still_focused, lingers) = simulate_filter_box_outside_click(true, Some(away));
        assert!(still_focused, "点击位于排除区域内时不应交出焦点");
        assert!(lingers, "点击位于排除区域内时不应取消选中");
    }

    // ── SQL 编辑器 ⌘A 全选不应把滚动条滚到文档末尾 ──
    // egui 全选时 primary 光标落在文档末尾，选区变化触发 scroll_to_rect 跟随，
    // 会把视口拖到底部；补丁在全选（无文本变更）时跳过跟随滚动。
    #[test]
    fn sql_editor_select_all_keeps_scroll_offset() {
        let ctx = egui::Context::default();
        ctx.set_fonts(egui::FontDefinitions::default());
        let id = egui::Id::new("sql-editor-select-all-scroll-test");
        // 200 行长文本，远超可视区，确保若触发跟随滚动会大幅跳动
        let mut text = (0..200)
            .map(|i| format!("SELECT {i:03}; -- line {i:03}\n"))
            .collect::<String>();

        let raw = |time: f64, events: Vec<egui::Event>| egui::RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events,
            ..Default::default()
        };
        let render = |ctx: &egui::Context, text: &mut String, focus: bool| -> f32 {
            let mut offset = 0.0f32;
            egui::CentralPanel::default().show(ctx, |ui| {
                let output = egui::ScrollArea::vertical()
                    .max_height(160.0)
                    .show(ui, |ui| {
                        let resp = ui.add_sized(
                            [760.0, 6000.0],
                            egui::TextEdit::multiline(text)
                                .id(id)
                                .font(egui::TextStyle::Monospace),
                        );
                        if focus {
                            resp.request_focus();
                        }
                    });
                offset = output.state.offset.y;
            });
            offset
        };

        // 第 1 帧：渲染并聚焦编辑器；随后注入"上一帧已有光标"的存储状态
        //（等价于用户先点击过编辑器——选区变化判定需要 prev 有光标，否则为
        // None 时不走滚动分支，无法复现真实场景）
        let _ = ctx.run(raw(1.0, vec![]), |ctx| {
            render(ctx, &mut text, true);
        });
        {
            let mut st = egui::TextEdit::load_state(&ctx, id).expect("应有 TextEdit 状态");
            st.cursor.set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(20),
            )));
            st.store(&ctx, id);
        }

        // 第 2 帧：⌘A 全选（滚动请求由 ScrollArea 于下一帧落位）
        let _ = ctx.run(
            raw(
                2.0,
                vec![egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: Some(egui::Key::A),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                }],
            ),
            |ctx| {
                render(ctx, &mut text, false);
            },
        );
        // 第 3 帧：观测最终滚动偏移
        let mut offset2 = 0.0f32;
        let _ = ctx.run(raw(3.0, vec![]), |ctx| {
            offset2 = render(ctx, &mut text, false);
        });

        // ⌘A 应真的产生覆盖全文的选区，防止用例因事件没送达而假通过
        let text_chars = text.chars().count();
        let selected_all = egui::TextEdit::load_state(&ctx, id)
            .map(|s| {
                s.cursor.char_range().is_some_and(|r| {
                    let [start, end] = r.sorted_cursors();
                    !r.is_empty() && end.index - start.index >= text_chars
                })
            })
            .unwrap_or(false);
        assert!(selected_all, "⌘A 后应选中全文");
        // 视口不应滚到底部（修复前会跳到约 6000 - 160 处）
        assert!(
            offset2 < 100.0,
            "全选后滚动条不应跳到底部（offset={offset2}）"
        );
    }

    // ── 连接/数据库下拉的搜索过滤 ──
    #[test]
    fn dropdown_search_filters_case_insensitive_substring() {
        let items = [
            ("localhost", false),
            ("10.91.51.10", false),
            ("10.91.51.11", false),
            ("Abc_Db", false),
        ];
        assert_eq!(dropdown_filtered_indices(&items, ""), vec![0, 1, 2, 3]);
        assert_eq!(dropdown_filtered_indices(&items, "51.1"), vec![1, 2]);
        assert_eq!(dropdown_filtered_indices(&items, "LOCAL"), vec![0]);
        assert_eq!(dropdown_filtered_indices(&items, "abc_"), vec![3]);
        assert!(dropdown_filtered_indices(&items, "nope").is_empty());
    }

    // ── Ctrl+Enter 执行光标所在语句：按未引用的分号切分 ──
    #[test]
    fn statement_at_cursor_splits_by_unquoted_semicolon() {
        let sql = "SELECT 1;\nSELECT ';' AS s;\nSELECT 3;";
        let char_index = |needle: &str| -> usize {
            sql[..sql.find(needle).expect("needle")].chars().count()
        };

        assert_eq!(
            find_statement_at_cursor(sql, Some(one(char_index("1;")))).as_deref(),
            Some("SELECT 1")
        );
        // 字符串里的分号不能切断语句
        assert_eq!(
            find_statement_at_cursor(sql, Some(one(char_index("AS s")))).as_deref(),
            Some("SELECT ';' AS s")
        );
        assert_eq!(
            find_statement_at_cursor(sql, Some(one(char_index("SELECT 3")))).as_deref(),
            Some("SELECT 3")
        );
    }

    // ── 默认行数限制：只给没有 LIMIT 的 SELECT 追加 ──
    #[test]
    fn default_row_limit_only_applies_to_plain_select() {
        assert_eq!(
            apply_default_row_limit("SELECT * FROM users", DatabaseKind::MySql).as_deref(),
            Some("SELECT * FROM users\nLIMIT 1000")
        );
        // 尾部分号会被去掉
        assert_eq!(
            apply_default_row_limit("select * from users;", DatabaseKind::Postgres).as_deref(),
            Some("select * from users\nLIMIT 1000")
        );
        // 已有 LIMIT 不重复追加
        assert!(apply_default_row_limit("SELECT * FROM users LIMIT 10", DatabaseKind::MySql).is_none());
        // 子查询里的 LIMIT 不算顶层 LIMIT，外层仍需限制
        assert_eq!(
            apply_default_row_limit(
                "SELECT * FROM t WHERE id IN (SELECT id FROM u LIMIT 10)",
                DatabaseKind::MySql
            )
            .as_deref(),
            Some("SELECT * FROM t WHERE id IN (SELECT id FROM u LIMIT 10)\nLIMIT 1000")
        );
        // WITH ... SELECT 追加；WITH ... UPDATE 不追加
        assert!(apply_default_row_limit("WITH c AS (SELECT 1) SELECT * FROM c", DatabaseKind::Postgres).is_some());
        assert!(apply_default_row_limit("WITH c AS (SELECT 1) UPDATE t SET a = 1", DatabaseKind::Postgres).is_none());
        // 字符串 / 注释里的 limit 不算
        assert!(apply_default_row_limit("SELECT 'limit' AS x FROM t", DatabaseKind::MySql).is_some());
        assert!(apply_default_row_limit("SELECT * -- limit 10\nFROM t", DatabaseKind::MySql).is_some());
        // 行锁、非查询不加
        assert!(apply_default_row_limit("SELECT * FROM t FOR UPDATE", DatabaseKind::MySql).is_none());
        assert!(apply_default_row_limit("SELECT * FROM t FOR UPDATE -- lock", DatabaseKind::MySql).is_none());
        assert!(apply_default_row_limit("UPDATE t SET a = 1", DatabaseKind::MySql).is_none());
        assert!(apply_default_row_limit("SHOW TABLES", DatabaseKind::MySql).is_none());
        assert!(apply_default_row_limit("EXPLAIN SELECT * FROM t", DatabaseKind::MySql).is_none());
        // Mongo find 链
        assert_eq!(
            apply_default_row_limit("db.users.find({})", DatabaseKind::MongoDb).as_deref(),
            Some("db.users.find({}).limit(1000)")
        );
        assert!(apply_default_row_limit("db.users.find({}).limit(10)", DatabaseKind::MongoDb).is_none());
    }

    // ── 仅查询：只放行只读查询语句 ──
    #[test]
    fn query_only_allows_read_statements() {
        for sql in [
            "SELECT * FROM users",
            "select 1",
            "WITH c AS (SELECT 1) SELECT * FROM c",
            "SHOW TABLES",
            "DESCRIBE users",
            "DESC users",
            "EXPLAIN SELECT * FROM t",
            "VALUES (1)",
            "TABLE users",
            "(SELECT 1)",
            "SET TIME ZONE '8'",
            "set time zone 8",
            "SET NAMES utf8mb4",
            "SET search_path TO public",
        ] {
            assert!(is_query_statement(sql, DatabaseKind::MySql), "{sql}");
        }
    }

    #[test]
    fn query_only_blocks_write_statements() {
        for sql in [
            "UPDATE t SET a = 1",
            "INSERT INTO t VALUES (1)",
            "DELETE FROM t",
            "DROP TABLE t",
            "ALTER TABLE t ADD c INT",
            "CREATE TABLE t (id INT)",
            "TRUNCATE TABLE t",
            "MERGE INTO t USING s ON t.id = s.id",
            "WITH c AS (SELECT 1) UPDATE t SET a = 1",
            "WITH c AS (SELECT 1) INSERT INTO t SELECT * FROM c",
            "CALL do_something()",
        ] {
            assert!(!is_query_statement(sql, DatabaseKind::MySql), "{sql}");
        }
    }

    #[test]
    fn query_only_classifies_mongo_shell_statements() {
        for sql in [
            "db.users.find({})",
            "db.users.findOne({ _id: 1 })",
            "db.users.aggregate([{ $match: {} }])",
            "db.getCollection('users').find({})",
            "db.users.countDocuments({})",
            "db.users.distinct('name')",
            "db.users.find({}).sort({ name: 1 }).limit(10)",
        ] {
            assert!(is_query_statement(sql, DatabaseKind::MongoDb), "{sql}");
        }
        for sql in [
            "db.users.insertOne({ name: 'a' })",
            "db.users.updateOne({ _id: 1 }, { $set: { name: 'a' } })",
            "db.users.deleteMany({})",
            "db.users.aggregate([{ $out: 'archive' }])",
            "db.users.aggregate([{ $merge: 'archive' }])",
            "use admin",
        ] {
            assert!(!is_query_statement(sql, DatabaseKind::MongoDb), "{sql}");
        }
    }

    // ── AI：插入编辑器的 SQL 代码块提取 ──
    #[test]
    fn extract_sql_code_blocks_picks_sql_fences() {
        let answer = "优化后的语句如下：\n\n```sql\nSELECT id FROM t WHERE a = 1;\n```\n\n说明：走索引。";
        assert_eq!(
            extract_sql_code_blocks(answer).as_deref(),
            Some("SELECT id FROM t WHERE a = 1;")
        );
        // 无语言标注的代码块也视为 SQL
        assert_eq!(
            extract_sql_code_blocks("```\nSELECT 1\n```").as_deref(),
            Some("SELECT 1")
        );
        // 非 SQL 代码块忽略；没有代码块时返回 None
        assert_eq!(
            extract_sql_code_blocks("```json\n{\"a\": 1}\n```").as_deref(),
            None
        );
        assert_eq!(extract_sql_code_blocks("纯文本回答"), None);
    }

    // ── AI：配置落盘时不包含 API Key ──
    #[test]
    fn ai_model_store_json_omits_api_key() {
        let mut store = ai_service::config::AiModelStore::default();
        store.add(
            "m".to_string(),
            ai_service::config::AiConfig {
                provider: ai_service::AiProviderKind::OpenAI {
                    api_key: "sk-secret-value".to_string(),
                    base_url: "https://api.openai.com/v1".to_string(),
                    model: "gpt-4o".to_string(),
                },
            },
        );
        let json = store.to_json();
        assert!(!json.contains("sk-secret-value"), "api_key 不应落盘: {json}");
        assert!(json.contains("gpt-4o"));
    }

    #[test]
    fn ai_model_store_accepts_legacy_plaintext_key() {
        // 旧版本把 api_key 一起写在 ui_state 里，读取时仍需兼容
        let json = r#"{"models":[{"name":"m","config":{"provider":{"OpenAI":{"api_key":"sk-old","base_url":"https://x/v1","model":"m1"}}}}],"active_index":0}"#;
        let store = ai_service::config::AiModelStore::from_json(json);
        match &store.active().expect("active").provider {
            ai_service::AiProviderKind::OpenAI { api_key, .. } => assert_eq!(api_key, "sk-old"),
            _ => panic!("unexpected provider"),
        }
        // 旧数据没有 id，加载时必须补齐稳定 id，否则密钥仍会按下标绑定
        assert!(!store.models[0].id.is_empty());
        assert!(ai_api_key_id(&store.models[0].id).starts_with("freedb_ai_api_key_model-"));
    }

    #[test]
    fn ai_model_store_keeps_ids_roundtrip() {
        let mut store = ai_service::config::AiModelStore::default();
        store.add(
            "m".to_string(),
            ai_service::config::AiConfig {
                provider: ai_service::AiProviderKind::OpenAI {
                    api_key: "secret".to_string(),
                    base_url: "https://x/v1".to_string(),
                    model: "m1".to_string(),
                },
            },
        );
        let id = store.models[0].id.clone();
        let reloaded = ai_service::config::AiModelStore::from_json(&store.to_json());
        assert_eq!(reloaded.models[0].id, id);
        // 序列化不包含 Key
        assert!(!store.to_json().contains("secret"));
    }

    // ── Shift+单击表名：从 SQL 文本中提取表引用 ──
    #[test]
    fn table_reference_token_reads_qualified_name() {
        let sql = "SELECT * FROM public.users u JOIN `orders` o ON u.id = o.id";
        let users = sql.find("users").unwrap();
        let users_char = sql[..users].chars().count();
        assert_eq!(
            table_reference_token_at(sql, users_char + 2),
            Some((Some("public".to_string()), "users".to_string()))
        );
        // 点在词尾（光标落在词后一个位置）也能取到整词
        let users_end = sql[..users + "users".len()].chars().count();
        assert_eq!(
            table_reference_token_at(sql, users_end),
            Some((Some("public".to_string()), "users".to_string()))
        );
        // 反引号会被去掉
        let orders = sql.find("orders").unwrap();
        let orders_char = sql[..orders].chars().count();
        assert_eq!(
            table_reference_token_at(sql, orders_char + 1),
            Some((None, "orders".to_string()))
        );
    }

    // ── MongoDB 数据页筛选：字符串列的值即使看起来像数字也必须加引号 ──

    fn mongo_string_column_definition() -> TableDefinition {
        TableDefinition {
            columns: vec![ColumnDefinition {
                name: "transactionOrderNo".to_string(),
                data_type: "String".to_string(),
                nullable: true,
                primary_key: false,
                unique: false,
                auto_increment: false,
                on_update_current_timestamp: false,
                default_value: None,
                comment: None,
            }],
            create_sql: None,
            table_comment: None,
            engine: None,
            charset: None,
        }
    }

    #[test]
    fn mongo_value_literal_keeps_quotes_for_string_column() {
        assert_eq!(
            mongo_value_literal("2026083102310175600000000", Some("String")),
            "\"2026083102310175600000000\""
        );
        assert_eq!(mongo_value_literal("123", Some("String")), "\"123\"");
        // 数值列仍生成无引号数字
        assert_eq!(mongo_value_literal("123", Some("Int64")), "123");
    }

    #[test]
    fn mongo_preview_cmd_quotes_string_column_value() {
        let filter = TableFilterState {
            clauses: vec![TableFilterClause {
                joiner: TableFilterJoiner::And,
                column: Some("transactionOrderNo".to_string()),
                column_type: Some("String".to_string()),
                operator: TableFilterOperator::Eq,
                value: "2026083102310175600000000".to_string(),
                second_value: String::new(),
                enabled: true,
            }],
        };
        let cmd = build_mongo_preview_cmd(
            "st_ng_aicapay_bal_v1",
            &filter,
            &TableSortState { clauses: Vec::new() },
            Some(1000),
            Some(0),
            Some(&mongo_string_column_definition()),
            None,
        );
        assert_eq!(
            cmd,
            "db.st_ng_aicapay_bal_v1.find({\"transactionOrderNo\": \"2026083102310175600000000\"}).limit(1000).skip(0)"
        );
    }

    /// 折叠候选按 SQL 内容缓存：内容未变时不重复扫描（大脚本下每帧重扫会卡顿）。
    #[test]
    fn refresh_folds_skips_rescan_when_sql_unchanged() {
        let mut tab = QueryTabState::new(None);
        tab.sql = "SELECT (\n  1\n), (\n  2\n)".to_string();
        tab.refresh_folds();
        assert!(!tab.fold_candidates.is_empty());

        tab.fold_candidates.clear();
        tab.refresh_folds();
        assert!(tab.fold_candidates.is_empty(), "SQL 未变化时不应重扫");

        tab.sql.push('\n');
        tab.refresh_folds();
        assert!(!tab.fold_candidates.is_empty(), "SQL 变化后应重新计算");
    }

    /// 集成链路：元数据缓存回填 SchemaCache 后，查询页在 FROM 后应提示表名。
    #[test]
    fn query_tab_suggests_tables_from_metadata_cache() {
        let entries = vec![CachedEntry {
            database: Some("shop".into()),
            schema: None,
            table: "orders".into(),
            is_view: false,
            columns: vec![],
        }];
        let mut cache = SchemaCache::new();
        apply_cached_metadata_entries(&mut cache, "conn-1", &entries);

        let mut tab = QueryTabState::new(Some("conn-1".to_string()));
        tab.database = Some("shop".into());
        tab.sql = "SELECT * FROM ord".to_string();
        tab.cursor_range = Some(one(17));

        let suggestions = build_query_autocomplete_suggestions(
            &tab,
            &cache,
            None,
            &AutocompleteUsageMemory::default(),
            &HashSet::new(),
        );
        assert!(
            suggestions.iter().any(|s| s.label == "orders"),
            "候选: {:?}",
            suggestions.iter().map(|s| s.label.as_str()).collect::<Vec<_>>()
        );
    }

    // ── 右侧文件面板：目录扫描只保留子目录与 *.sql，隐藏项忽略 ──
    #[test]
    fn files_read_dir_keeps_folders_and_sql_files_sorted() {
        let root = std::env::temp_dir().join(format!(
            "freedb-files-panel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(root.join("b_dir")).unwrap();
        std::fs::create_dir_all(root.join("a_dir")).unwrap();
        std::fs::write(root.join("z.sql"), "SELECT 1;").unwrap();
        std::fs::write(root.join("A.SQL"), "SELECT 2;").unwrap();
        std::fs::write(root.join("notes.txt"), "ignored").unwrap();
        std::fs::write(root.join(".hidden.sql"), "SELECT 3;").unwrap();

        let entries = DesktopApp::files_read_dir(&root);
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["a_dir", "b_dir", "A.SQL", "z.sql"]);
        assert!(entries[0].is_dir);
        assert!(entries[1].is_dir);
        assert!(!entries[2].is_dir);

        std::fs::remove_dir_all(&root).ok();
    }

    fn test_temp_dir(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "freedb-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ))
    }

    // ── 文件面板：复制时自动生成不冲突的文件名 ──
    #[test]
    fn unique_dest_path_appends_copy_suffix() {
        let root = test_temp_dir("files-copy-name");
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(unique_dest_path(&root, "fresh.sql"), root.join("fresh.sql"));
        std::fs::write(root.join("report.sql"), "select 1;").unwrap();
        assert_eq!(
            unique_dest_path(&root, "report.sql"),
            root.join("report - 副本.sql")
        );
        std::fs::write(root.join("report - 副本.sql"), "select 2;").unwrap();
        assert_eq!(
            unique_dest_path(&root, "report.sql"),
            root.join("report - 副本 (2).sql")
        );
        std::fs::remove_dir_all(&root).ok();
    }

    // ── 文件面板：粘贴目录时递归复制子目录与文件 ──
    #[test]
    fn copy_dir_recursive_copies_nested_entries() {
        let root = test_temp_dir("files-copy-dir");
        let source = root.join("scripts");
        std::fs::create_dir_all(source.join("nested")).unwrap();
        std::fs::write(source.join("a.sql"), "select 1;").unwrap();
        std::fs::write(source.join("nested/b.sql"), "select 2;").unwrap();
        let destination = root.join("scripts - 副本");

        copy_dir_recursive(&source, &destination).unwrap();

        assert_eq!(
            std::fs::read_to_string(destination.join("a.sql")).unwrap(),
            "select 1;"
        );
        assert_eq!(
            std::fs::read_to_string(destination.join("nested/b.sql")).unwrap(),
            "select 2;"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    // ── 文件面板：新建名称校验（默认留空，直接输入） ──
    #[test]
    fn files_name_validation_rejects_empty_and_separators() {
        assert!(DesktopApp::files_validate_name("").is_err());
        assert!(DesktopApp::files_validate_name("   ").is_err());
        assert!(DesktopApp::files_validate_name("a/b.sql").is_err());
        assert!(DesktopApp::files_validate_name("a\\b.sql").is_err());
        assert!(DesktopApp::files_validate_name("..").is_err());
        assert_eq!(
            DesktopApp::files_validate_name("  report.sql  ").unwrap(),
            "report.sql"
        );
    }

    // ── 多语句结果：单个结果页可关闭，选中下标与当前结果保持有效 ──
    #[test]
    fn closing_query_result_keeps_selection_in_range() {
        let mut tab = QueryTabState::new(None);
        for _ in 0..3 {
            tab.multi_results.push(Some(QueryResult::empty("")));
            tab.multi_statements.push("select 1".to_string());
        }
        tab.result = tab.multi_results[2].clone();
        tab.selected_result_index = 2;

        // 关闭选中结果之前的一项：选中项前移一位
        close_query_result(&mut tab, 0);
        assert_eq!(tab.multi_results.len(), 2);
        assert_eq!(tab.multi_statements.len(), 2);
        assert_eq!(tab.selected_result_index, 1);
        assert!(tab.result.is_some());

        // 关闭当前选中的最后一项：下标回落到新的末尾
        close_query_result(&mut tab, 1);
        assert_eq!(tab.multi_results.len(), 1);
        assert_eq!(tab.selected_result_index, 0);
        assert!(tab.result.is_some());

        // 关闭最后一个结果：清空结果并切到消息页
        close_query_result(&mut tab, 0);
        assert!(tab.multi_results.is_empty());
        assert!(tab.multi_statements.is_empty());
        assert!(tab.result.is_none());
        assert!(matches!(tab.active_bottom_tab, QueryBottomTab::Messages));
    }

    // ── 每次执行追加新的结果页，并自动切到最新一个 ──
    #[test]
    fn pushing_query_result_appends_and_selects_newest() {
        let mut tab = QueryTabState::new(None);
        push_query_result(&mut tab, QueryResult::empty(""), "select 1".to_string());
        assert_eq!(tab.multi_results.len(), 1);
        assert_eq!(tab.selected_result_index, 0);

        push_query_result(&mut tab, QueryResult::empty(""), "select 2".to_string());
        assert_eq!(tab.multi_results.len(), 2);
        assert_eq!(
            tab.multi_statements,
            vec!["select 1".to_string(), "select 2".to_string()]
        );
        assert_eq!(tab.selected_result_index, 1);
        assert_eq!(tab.result_selections.len(), 2);
        assert_eq!(tab.result_serials, vec![1, 2]);
        assert!(tab.result.is_some());

        // 关闭历史结果后不重新编号：剩余结果仍叫「结果2」
        close_query_result(&mut tab, 0);
        assert_eq!(tab.result_serials, vec![2]);
        assert_eq!(tab.selected_result_index, 0);
        push_query_result(&mut tab, QueryResult::empty(""), "select 3".to_string());
        assert_eq!(tab.result_serials, vec![2, 3]);
    }

    // ── 结果页右键批量关闭：关闭左侧 / 右侧 / 其他 / 所有 ──
    #[test]
    fn closing_result_ranges_keeps_expected_tabs() {
        fn build_tab() -> QueryTabState {
            let mut tab = QueryTabState::new(None);
            for index in 0..5 {
                push_query_result(
                    &mut tab,
                    QueryResult::empty(""),
                    format!("select {index}"),
                );
            }
            tab
        }

        let mut tab = build_tab();
        tab.selected_result_index = 2;
        close_query_results(&mut tab, 2, QueryResultCloseScope::Left);
        assert_eq!(tab.result_serials, vec![3, 4, 5]);
        assert_eq!(tab.selected_result_index, 0);
        assert_eq!(tab.multi_statements.len(), 3);

        let mut tab = build_tab();
        tab.selected_result_index = 2;
        close_query_results(&mut tab, 1, QueryResultCloseScope::Right);
        assert_eq!(tab.result_serials, vec![1, 2]);
        assert_eq!(tab.selected_result_index, 1);

        let mut tab = build_tab();
        tab.selected_result_index = 2;
        close_query_results(&mut tab, 4, QueryResultCloseScope::Others);
        assert_eq!(tab.result_serials, vec![5]);
        assert_eq!(tab.selected_result_index, 0);

        let mut tab = build_tab();
        close_query_results(&mut tab, 0, QueryResultCloseScope::All);
        assert!(tab.multi_results.is_empty());
        assert_eq!(tab.multi_results.capacity(), 0);
        assert!(tab.multi_statements.is_empty());
        assert!(tab.result_serials.is_empty());
        assert!(tab.result_selections.is_empty());
        assert!(tab.result.is_none());
        assert_eq!(tab.next_result_serial, 1);

        // 关闭所有后重新查询只出现新结果，被关闭的历史不会复活
        push_query_result(&mut tab, QueryResult::empty(""), "select 9".to_string());
        assert_eq!(tab.result_serials, vec![1]);
        assert_eq!(tab.multi_statements.len(), 1);
    }

    /// 端到端集成：连接树写表清单 → 重启后读取元数据缓存 → 回填 SchemaCache
    /// → 查询页 FROM 后提示表名；列缓存同理。
    #[test]
    fn end_to_end_metadata_cache_to_table_suggestions() {
        let cache_db = metadata_cache::MetadataCache::in_memory().unwrap();
        cache_db
            .save_table_list(
                "conn-1",
                &[
                    CachedEntry {
                        database: Some("shop".into()),
                        schema: None,
                        table: "orders".into(),
                        is_view: false,
                        columns: vec![],
                    },
                    CachedEntry {
                        database: Some("shop".into()),
                        schema: None,
                        table: "customers".into(),
                        is_view: false,
                        columns: vec![],
                    },
                ],
            )
            .unwrap();
        cache_db
            .merge_for_connection(
                "conn-1",
                &[CachedEntry {
                    database: Some("shop".into()),
                    schema: None,
                    table: "orders".into(),
                    is_view: false,
                    columns: vec![ColumnDefinition {
                        name: "id".into(),
                        data_type: "int".into(),
                        nullable: false,
                        primary_key: true,
                        unique: false,
                        auto_increment: false,
                        on_update_current_timestamp: false,
                        default_value: None,
                        comment: None,
                    }],
                }],
            )
            .unwrap();

        // 等价于启动时 ensure_metadata_cache 的后台读取结果
        let entries = cache_db.load_for_connection("conn-1").unwrap();
        let mut schema = SchemaCache::new();
        apply_cached_metadata_entries(&mut schema, "conn-1", &entries);
        assert!(schema.has_tables("conn-1"));

        let mut tab = QueryTabState::new(Some("conn-1".to_string()));
        tab.database = Some("shop".into());
        tab.sql = "SELECT * FROM ord".to_string();
        tab.cursor_range = Some(one(17));
        let tables = build_query_autocomplete_suggestions(
            &tab,
            &schema,
            None,
            &AutocompleteUsageMemory::default(),
            &HashSet::new(),
        );
        assert!(
            tables.iter().any(|s| s.label == "orders"),
            "候选: {:?}",
            tables.iter().map(|s| s.label.as_str()).collect::<Vec<_>>()
        );

        // 列也能补全
        tab.sql = "SELECT * FROM orders WHERE i".to_string();
        tab.cursor_range = Some(one(28));
        let columns = build_query_autocomplete_suggestions(
            &tab,
            &schema,
            None,
            &AutocompleteUsageMemory::default(),
            &HashSet::new(),
        );
        assert!(
            columns.iter().any(|s| s.label == "id"),
            "候选: {:?}",
            columns.iter().map(|s| s.label.as_str()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn statement_boundary_follows_dialect_comment_rules() {
        let sql = "SELECT 1--x; ignore\n; SELECT 2;";
        let pg = find_statement_at_index_for(sql, 0, DatabaseKind::Postgres).expect("PG 语句");
        assert!(pg.contains("--x; ignore"), "{pg}");
        assert!(!pg.contains("SELECT 2"), "{pg}");

        let my = find_statement_at_index_for(sql, 0, DatabaseKind::MySql).expect("MySQL 语句");
        assert!(!my.contains("ignore"), "{my}");
    }

    #[test]
    fn statement_boundary_ignores_semicolon_in_dollar_quotes() {
        let sql = "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1; $$ LANGUAGE sql; SELECT 2;";
        let stmt = find_statement_at_index_for(sql, 0, DatabaseKind::Postgres)
            .expect("应找到第一条语句");
        assert!(stmt.contains("SELECT 1;"), "{stmt}");
        assert!(!stmt.contains("SELECT 2"), "{stmt}");
    }

    #[test]
    fn current_result_is_not_stored_twice() {
        let mut tab = QueryTabState::new(None);
        push_query_result(&mut tab, QueryResult::empty(""), "SELECT 1".into());
        assert!(tab.result.is_some());
        assert!(
            tab.multi_results[0].is_none(),
            "当前展示结果不应在 multi_results 中重复存一份"
        );

        push_query_result(&mut tab, QueryResult::empty(""), "SELECT 2".into());
        assert!(
            tab.multi_results[0].is_some(),
            "旧结果应在切换时放回槽位"
        );
        assert!(
            tab.multi_results[1].is_none(),
            "新结果只保存在 result 中"
        );
    }

    #[test]
    fn statement_boundary_handles_doubled_quotes() {
        // 双写引号不允许让扫描器把后面的语句一起吞进来
        let sql = "SELECT 'O''Brien'; DELETE FROM t WHERE id = 1;";
        let end = sql.chars().count();
        let second = find_statement_at_index(sql, end).expect("应找到第二条语句");
        assert_eq!(second, "DELETE FROM t WHERE id = 1");

        let first = find_statement_at_index(sql, 0).expect("应找到第一条语句");
        assert!(first.starts_with("SELECT 'O''Brien'"), "{first}");
        assert!(!first.contains("DELETE"), "{first}");
    }

    #[test]
    fn statement_boundary_ignores_semicolon_in_comments() {
        let sql = "SELECT 1 -- a;b\n; SELECT 2;";
        let stmt = find_statement_at_index(sql, 0).expect("应找到语句");
        assert!(stmt.starts_with("SELECT 1"), "{stmt}");
        assert!(!stmt.contains("SELECT 2"), "{stmt}");
    }

    #[test]
    fn mysql_literals_escape_backslashes() {
        let value = r"C:\temp\a'b";
        let mysql = sql_string_literal(value, DatabaseKind::MySql);
        assert_eq!(mysql, r"'C:\\temp\\a''b'");
        // PostgreSQL 的 standard_conforming_strings 下反斜杠是普通字符
        let postgres = sql_string_literal(value, DatabaseKind::Postgres);
        assert_eq!(postgres, r"'C:\temp\a''b'");
    }

    // ── 待保存修改以行号索引：排序 / 切换结果 / 关闭结果前必须拦截 ──

    fn result_with_ids(ids: &[i64]) -> QueryResult {
        let mut result = QueryResult::empty("");
        result.message = None;
        result.columns = vec!["id".to_string(), "name".to_string()];
        result.rows = ids
            .iter()
            .map(|id| {
                let mut row = BTreeMap::new();
                row.insert("id".to_string(), QueryCellValue::Text(id.to_string()));
                row.insert("name".to_string(), QueryCellValue::Text(format!("name{id}")));
                row
            })
            .collect();
        result
    }

    fn edit_context_with_pending(pending: bool) -> QueryEditContext {
        let mut ctx = QueryEditContext {
            table_ref: TableRef {
                connection_id: "c1".to_string(),
                database: Some("db".to_string()),
                schema: None,
                table: "t".to_string(),
                is_view: false,
            },
            database_kind: DatabaseKind::MySql,
            definition: None,
            source_sql: "SELECT * FROM t".to_string(),
            editing_cell: None,
            pending_cell_changes: BTreeMap::new(),
            committed_edit_this_frame: false,
            deferred_save_action: false,
        };
        if pending {
            ctx.pending_cell_changes.insert(
                (0, "name".to_string()),
                PendingCellChange {
                    column: "name".to_string(),
                    old_value: "name1".to_string(),
                    old_is_null: false,
                    new_value: "changed".to_string(),
                    new_is_null: false,
                },
            );
        }
        ctx
    }

    fn ids_of(result: &QueryResult) -> Vec<String> {
        result
            .rows
            .iter()
            .map(|row| {
                row.get("id")
                    .and_then(|value| value.as_text())
                    .unwrap_or_default()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn unsaved_changes_track_pending_and_dirty_editor() {
        assert!(!edit_context_with_pending(false).has_unsaved_changes());
        assert!(edit_context_with_pending(true).has_unsaved_changes());

        let mut ctx = edit_context_with_pending(false);
        ctx.editing_cell = Some(TableCellEditState {
            target: TableEditTarget::ExistingRow(0),
            column: "name".to_string(),
            value: "typing".to_string(),
            is_null: false,
            original_value: "name1".to_string(),
            original_is_null: false,
            focus_requested: false,
        });
        assert!(ctx.has_unsaved_changes(), "正在编辑但未提交的输入也算未保存");
        if let Some(edit) = ctx.editing_cell.as_mut() {
            edit.value = edit.original_value.clone();
        }
        assert!(!ctx.has_unsaved_changes(), "输入未变化时不应拦截");
    }

    #[test]
    fn result_sort_is_blocked_while_cell_edits_pending() {
        let mut result = result_with_ids(&[1, 2, 3]);
        let mut sort_state = TableSortState { clauses: Vec::new() };

        let applied = apply_table_sort_choice(&mut result, &mut sort_state, "id", true, true);
        assert!(!applied, "有未保存修改时必须拒绝排序");
        assert_eq!(ids_of(&result), vec!["1", "2", "3"], "被拦截时行顺序不能变");
        assert!(sort_state.clauses.is_empty(), "被拦截时不能写入排序状态");

        let applied = apply_table_sort_choice(&mut result, &mut sort_state, "id", true, false);
        assert!(applied);
        assert_eq!(ids_of(&result), vec!["3", "2", "1"]);
    }

    #[test]
    fn result_switch_is_blocked_while_cell_edits_pending() {
        let mut tab = QueryTabState::new(None);
        push_query_result(&mut tab, result_with_ids(&[1]), "select 1".to_string());
        push_query_result(&mut tab, result_with_ids(&[2]), "select 2".to_string());

        tab.edit_context = Some(edit_context_with_pending(true));
        assert!(!switch_query_result(&mut tab, 0), "有未保存修改时必须拒绝切换");
        assert_eq!(tab.selected_result_index, 1);
        assert_eq!(ids_of(tab.result.as_ref().expect("当前结果")), vec!["2"]);

        tab.edit_context = Some(edit_context_with_pending(false));
        assert!(switch_query_result(&mut tab, 0));
        assert_eq!(tab.selected_result_index, 0);
        assert_eq!(ids_of(tab.result.as_ref().expect("切换后结果")), vec!["1"]);
    }

    // ── 「解释」必须覆盖脚本里的每一条语句，不能留下裸 DML ──

    #[test]
    fn explain_never_leaves_plain_dml_in_script() {
        let statements = super::exec::build_explain_statements(
            "EXPLAIN SELECT 1;\nDELETE FROM t;",
            DatabaseKind::MySql,
        );
        assert_eq!(statements.len(), 2, "{statements:?}");
        assert!(statements[0].eq_ignore_ascii_case("EXPLAIN SELECT 1"), "{statements:?}");
        assert!(statements[1].eq_ignore_ascii_case("EXPLAIN DELETE FROM t"), "{statements:?}");
        assert!(
            statements
                .iter()
                .all(|statement| statement.to_ascii_lowercase().starts_with("explain")),
            "每条语句都必须带 EXPLAIN，否则会被真实执行: {statements:?}"
        );
    }

    #[test]
    fn explain_mongo_appends_to_every_statement() {
        let statements = super::exec::build_explain_statements(
            "db.users.find({}); db.users.deleteMany({});",
            DatabaseKind::MongoDb,
        );
        assert_eq!(statements.len(), 2, "{statements:?}");
        assert!(statements[0].ends_with(".explain()"), "{statements:?}");
        assert!(statements[1].ends_with(".explain()"), "{statements:?}");
    }

    // ── 替换：匹配区间过期时只能拒绝，不能越界切片 ──

    #[test]
    fn replace_rejects_stale_or_invalid_ranges() {
        let mut find = EditorFindState::default();
        find.replace_text = "X".to_string();

        find.last_sql = "abc".to_string();
        find.matches = vec![(0, 99)];
        assert!(find.replace("abc").is_none(), "越界区间必须拒绝，不能 panic");
        assert!(find.replace_all("abc").is_none(), "全部替换同样不能越界");

        find.matches = vec![(0, 3)];
        assert!(find.replace("abcd").is_none(), "SQL 已变化时旧匹配必须失效");

        find.last_sql = "中文".to_string();
        find.matches = vec![(0, 1)];
        assert!(find.replace("中文").is_none(), "不能切在多字节字符中间");

        find.last_sql = "abc".to_string();
        find.matches = vec![(0, 3)];
        assert_eq!(find.replace("abc"), Some("X".to_string()));
    }

    // ── 搜索导航下标必须夹紧，避免切换正则后越界 ──

    #[test]
    fn search_index_is_clamped_to_matches_len() {
        assert_eq!(clamp_search_index(5, 3), 2);
        assert_eq!(clamp_search_index(0, 0), 0);
        assert_eq!(clamp_search_index(1, 4), 1);
    }

    // ── 无主键不能按行定位；结构页主键/自增变更必须落到 DDL ──

    fn sample_table_ref() -> TableRef {
        TableRef {
            connection_id: "c1".to_string(),
            database: Some("db".to_string()),
            schema: None,
            table: "t".to_string(),
            is_view: false,
        }
    }

    fn sample_column(name: &str, primary_key: bool, auto_increment: bool) -> ColumnDefinition {
        ColumnDefinition {
            name: name.to_string(),
            data_type: "int".to_string(),
            nullable: false,
            primary_key,
            unique: false,
            auto_increment,
            on_update_current_timestamp: false,
            default_value: None,
            comment: None,
        }
    }

    fn sample_editable(name: &str, primary_key: bool, auto_increment: bool) -> EditableColumn {
        EditableColumn {
            name: name.to_string(),
            original_name: name.to_string(),
            data_type: "int".to_string(),
            nullable: false,
            primary_key,
            auto_increment,
            on_update_current_timestamp: false,
            default_value: String::new(),
            comment: String::new(),
            is_new: false,
            is_dropped: false,
            needs_focus: false,
        }
    }

    #[test]
    fn row_match_refuses_table_without_primary_key() {
        let table = sample_table_ref();
        let mut row = BTreeMap::new();
        row.insert("a".to_string(), QueryCellValue::Text("1".to_string()));
        row.insert("b".to_string(), QueryCellValue::Text("2".to_string()));
        assert!(
            build_table_row_match_clause(DatabaseKind::MySql, None, &row, &table).is_none(),
            "无主键时不能退化为全列匹配"
        );
        let definition = TableDefinition {
            columns: vec![
                sample_column("a", false, false),
                sample_column("b", false, false),
            ],
            create_sql: None,
            table_comment: None,
            engine: None,
            charset: None,
        };
        assert!(
            build_table_row_match_clause(DatabaseKind::MySql, Some(&definition), &row, &table)
                .is_none(),
            "定义里没有主键列时同样必须拒绝"
        );
    }

    #[test]
    fn structure_change_emits_primary_key_and_auto_increment() {
        let table = sample_table_ref();
        let original = vec![sample_column("id", false, false)];
        let edited = vec![sample_editable("id", true, true)];
        let sql = generate_alter_table_sql(
            &table,
            &original,
            &edited,
            &[],
            &BTreeSet::new(),
            &[],
            DatabaseKind::MySql,
            None,
            "",
            "",
            "",
            None,
            None,
        )
        .expect("MySQL 应能生成 DDL");
        let pk_position = sql.find("ADD PRIMARY KEY").expect("应生成主键 DDL");
        let auto_position = sql.find("AUTO_INCREMENT").expect("应生成自增 DDL");
        assert!(
            pk_position < auto_position,
            "MySQL 要求先有键再设 AUTO_INCREMENT: {sql}"
        );
    }

    #[test]
    fn structure_change_rejects_sqlite_primary_key_change() {
        let table = sample_table_ref();
        let original = vec![sample_column("id", false, false)];
        let edited = vec![sample_editable("id", true, false)];
        let error = generate_alter_table_sql(
            &table,
            &original,
            &edited,
            &[],
            &BTreeSet::new(),
            &[],
            DatabaseKind::Sqlite,
            None,
            "",
            "",
            "",
            None,
            None,
        )
        .expect_err("SQLite 不支持修改主键");
        assert!(error.contains("SQLite"), "{error}");
    }

    // ── 新建查询沿用激活标签页的连接/库 ──

    #[test]
    fn tab_connection_context_follows_query_tab() {
        let mut tab = QueryTabState::new(Some("conn-1".to_string()));
        tab.database = Some("shop".to_string());
        assert_eq!(
            super::tabs::tab_connection_context(&WorkspaceTab::Query(tab)),
            Some(("conn-1".to_string(), Some("shop".to_string())))
        );
        assert!(
            super::tabs::tab_connection_context(&WorkspaceTab::Query(QueryTabState::new(None)))
                .is_none(),
            "未选连接的空白查询页没有上下文"
        );
        assert!(super::tabs::tab_connection_context(&WorkspaceTab::Dashboard).is_none());
    }

    #[test]
    fn tab_context_ignores_empty_connection_and_database() {
        let mut tab = QueryTabState::new(Some("conn-1".to_string()));
        tab.database = Some(String::new());
        assert_eq!(
            super::tabs::tab_connection_context(&WorkspaceTab::Query(tab)),
            Some(("conn-1".to_string(), None)),
            "空库名应视为未指定"
        );
        assert!(
            super::tabs::tab_connection_context(&WorkspaceTab::Query(QueryTabState::new(Some(
                String::new()
            ))))
            .is_none(),
            "空连接 id 不算上下文"
        );
    }

    #[test]
    fn request_saved_query_locate_expands_ancestors() {
        use crate::saved_query_tree::{conn_node_key, db_node_key};
        let mut tab = QueryTabState::new(None);
        tab.all_saved_queries = vec![core_domain::SavedQueryEntry {
            id: "q1".to_string(),
            connection_id: "c1".to_string(),
            database: Some("db1".to_string()),
            title: "t".to_string(),
            sql_text: String::new(),
            saved_at: chrono::Utc::now(),
            sort_order: 0,
            connection_name: None,
        }];
        tab.selected_saved_query_id = Some("q1".to_string());
        tab.saved_query_tree_collapsed.insert(conn_node_key("c1"));
        tab.saved_query_tree_collapsed
            .insert(db_node_key("c1", "db1"));
        super::sidebar_panels::request_saved_query_locate(&mut tab);
        assert_eq!(tab.saved_query_locate_target.as_deref(), Some("query:q1"));
        assert!(
            tab.saved_query_tree_collapsed.is_empty(),
            "定位时应展开连接/库祖先路径"
        );
    }

    #[test]
    fn result_page_statement_follows_selected_index() {
        let mut tab = QueryTabState::new(None);
        tab.multi_statements = vec!["select 1".to_string(), "select 2".to_string()];
        tab.selected_result_index = 1;
        assert_eq!(
            super::result_page_statement(&tab).as_deref(),
            Some("select 2")
        );
        tab.selected_result_index = 9;
        assert!(super::result_page_statement(&tab).is_none());
    }

    #[test]
    fn refresh_statement_prefers_last_batch() {
        let mut tab = QueryTabState::new(None);
        tab.multi_statements = vec!["EXECUTE stmt1".to_string()];
        tab.selected_result_index = 0;
        assert_eq!(
            super::refresh_statement(&tab).as_deref(),
            Some("EXECUTE stmt1"),
            "没有批次记录时退回当前结果页语句"
        );
        tab.last_execute_batch = Some("SET @a = 1; EXECUTE stmt1; EXECUTE stmt2".to_string());
        assert_eq!(
            super::refresh_statement(&tab).as_deref(),
            Some("SET @a = 1; EXECUTE stmt1; EXECUTE stmt2"),
            "有批次记录时整批重跑，保留多结果页"
        );
    }

    #[test]
    fn resolves_dynamic_execute_sql_from_set_concat() {
        let statements = vec![
            "set @order_id:='PC1022881280481558607';".to_string(),
            "set @db:= substring(@order_id,-2,1);".to_string(),
            "set @tbl:= substring(@order_id,-1,1);".to_string(),
            "set @sql1 = CONCAT('SELECT * from testing_zeus_plutus_',@db,'.pmt_order_original_',@tbl,' where order_id = \"',@order_id,'\"');".to_string(),
            "prepare stmt1 from @sql1;".to_string(),
            "EXECUTE stmt1;".to_string(),
        ];
        let sql = super::resolve_variable_value("@sql1", &statements).expect("应还原 @sql1");
        assert!(sql.contains("testing_zeus_plutus_0.pmt_order_original_7"), "{sql}");
        assert!(sql.contains("PC1022881280481558607"), "{sql}");
        let table = super::analyze_simple_select(&sql, "conn", None, DatabaseKind::MySql)
            .expect("应识别为单表查询");
        assert_eq!(table.schema.as_deref(), Some("testing_zeus_plutus_0"));
        assert_eq!(table.table, "pmt_order_original_7");
    }

    #[test]
    fn set_value_tolerates_inline_hash_comment() {
        let statements = vec!["set @id := 'abc'; # note".to_string()];
        assert_eq!(
            super::resolve_variable_value("@id", &statements).as_deref(),
            Some("abc")
        );
    }

    #[test]
    fn substring_negative_beyond_length_is_empty() {
        let statements = vec!["set @v := substring('abc', -5, 2);".to_string()];
        assert_eq!(
            super::resolve_variable_value("@v", &statements).as_deref(),
            Some("")
        );
    }

    #[test]
    fn analyze_select_keeps_database_for_postgres_schema() {
        let table = super::analyze_simple_select(
            "SELECT * FROM billing.orders WHERE id = 1",
            "conn",
            Some("app_db"),
            DatabaseKind::Postgres,
        )
        .expect("simple select");
        assert_eq!(table.schema.as_deref(), Some("billing"));
        assert_eq!(
            table.database.as_deref(),
            Some("app_db"),
            "PG 的 schema 不能当成库名"
        );
    }

    #[test]
    fn analyze_select_uses_qualified_database_for_mysql() {
        let table = super::analyze_simple_select(
            "SELECT * FROM other_db.orders",
            "conn",
            Some("app_db"),
            DatabaseKind::MySql,
        )
        .expect("simple select");
        assert_eq!(table.database.as_deref(), Some("other_db"));
    }

    #[test]
    fn query_only_allows_prepared_select_batch() {
        let statements = vec![
            "-- SELECT @db;\nset @order_id:='PC1022881280481558607';".to_string(),
            "set @db:= substring(@order_id,-2,1);".to_string(),
            "set @tbl:= substring(@order_id,-1,1);".to_string(),
            "set @sql1 = CONCAT('SELECT * from testing_zeus_plutus_',@db,'.pmt_order_original_',@tbl,' where order_id = \"',@order_id,'\"');".to_string(),
            "prepare stmt1 from @sql1;".to_string(),
            "EXECUTE stmt1;".to_string(),
        ];
        assert!(
            super::find_query_only_violation(&statements, DatabaseKind::MySql).is_none(),
            "整批应放行"
        );
    }

    #[test]
    fn query_only_blocks_prepared_delete() {
        let statements = vec![
            "set @sql = 'DELETE FROM t'".to_string(),
            "prepare s from @sql".to_string(),
            "execute s".to_string(),
        ];
        assert!(
            super::find_query_only_violation(&statements, DatabaseKind::MySql).is_some(),
            "还原出 DELETE 必须拦截"
        );
    }

    #[test]
    fn query_only_still_blocks_system_variable_set() {
        assert!(
            super::find_query_only_violation(
                &["SET GLOBAL max_connections = 100".to_string()],
                DatabaseKind::MySql
            )
            .is_some()
        );
    }

    #[test]
    fn query_only_blocks_global_system_variable_set() {
        for statement in [
            "SET @@global.max_connections = 100",
            "SET PERSIST max_connections = 100",
        ] {
            assert!(
                super::find_query_only_violation(
                    &[statement.to_string()],
                    DatabaseKind::MySql
                )
                .is_some(),
                "应拦截: {statement}"
            );
        }
    }

    #[test]
    fn query_only_allows_batch_with_leading_comments() {
        let statements = vec![
            "-- SELECT @db;\nset @order_id := 'PC1022881280481558607';".to_string(),
            "-- SELECT @tbl;\nset @db := substring(@order_id, -2, 1);".to_string(),
            "set @tbl := substring(@order_id, -1, 1);".to_string(),
            "-- SELECT @sql;\nset @sql1 = CONCAT('SELECT * from testing_zeus_plutus_',@db,'.pmt_order_original_',@tbl,' where order_id = \"',@order_id,'\"');".to_string(),
            "-- SELECT @sql;\nprepare stmt1 from @sql1;".to_string(),
            "EXECUTE stmt1;".to_string(),
        ];
        assert!(
            super::find_query_only_violation(&statements, DatabaseKind::MySql).is_none(),
            "整批应放行"
        );
    }

    #[test]
    fn query_only_allows_real_dynamic_execute_script() {
        use crate::sql_text::split_sql_statements_for;
        let script = r#"set @order_id:='PC1022881280481558607'; #EB3125331976074297 EBPC713710659505750022
set @db:= substring(@order_id,-2,1);
set @tbl:= substring(@order_id,-1,1);

-- SELECT @db;         
-- SELECT @tbl;
--   a
set @sql1 = CONCAT('SELECT * from testing_zeus_plutus_',@db,'.pmt_order_original_',@tbl,
' where order_id = "',@order_id,'"');
set @sql2 = CONCAT('SELECT * from testing_zeus_plutus_',@db,'.pmt_payment_order_',@tbl,
' where order_id = "',@order_id,'"');
set @sql3 = CONCAT('SELECT * from testing_zeus_plutus_',@db,'.pmt_payment_flow_',@tbl,
' where order_id = "',@order_id,'"');
set @sql4 = CONCAT('SELECT * from testing_zeus_plutus_',@db,'.pmt_order_original_ext_',@tbl,
' where order_id = "',@order_id,'"');
set @sql5 = CONCAT('SELECT * from testing_zeus_plutus_',@db,'.pmt_payment_flow_ext_',@tbl,
' where order_id = "',@order_id,'"');
-- SELECT @sql;
prepare stmt1 from @sql1;
prepare stmt2 from @sql2;
prepare stmt3 from @sql3;
prepare stmt4 from @sql4;
prepare stmt5 from @sql5;

EXECUTE stmt1;
EXECUTE stmt2;
EXECUTE stmt3;
EXECUTE stmt4;
EXECUTE stmt5;"#;
        let statements = split_sql_statements_for(script, DatabaseKind::MySql);
        assert!(statements.len() >= 15, "拆句结果: {statements:#?}");
        assert!(
            super::find_query_only_violation(&statements, DatabaseKind::MySql).is_none(),
            "整批应放行: {statements:#?}"
        );
    }

    #[test]
    fn query_only_blocks_reprepared_delete() {
        let statements = vec![
            "set @sql = 'SELECT 1'".to_string(),
            "prepare s from @sql".to_string(),
            "set @sql = 'DELETE FROM t'".to_string(),
            "prepare s from @sql".to_string(),
            "execute s".to_string(),
        ];
        assert!(
            super::find_query_only_violation(&statements, DatabaseKind::MySql).is_some(),
            "最后一次 PREPARE 是 DELETE，必须拦截"
        );
    }

    #[test]
    fn query_only_allows_reprepared_select() {
        let statements = vec![
            "set @sql = 'DELETE FROM t'".to_string(),
            "prepare s from @sql".to_string(),
            "set @sql = 'SELECT 1'".to_string(),
            "prepare s from @sql".to_string(),
            "execute s".to_string(),
        ];
        assert!(
            super::find_query_only_violation(&statements, DatabaseKind::MySql).is_none(),
            "执行时最后准备的是 SELECT，应放行"
        );
    }

    #[test]
    fn prepared_sql_is_none_when_executions_differ() {
        let statements = vec![
            "set @sql = 'SELECT 1'".to_string(),
            "prepare s from @sql".to_string(),
            "execute s".to_string(),
            "set @sql = 'SELECT 2'".to_string(),
            "prepare s from @sql".to_string(),
            "execute s".to_string(),
        ];
        assert!(super::prepared_statement_sql("execute s", &statements).is_none());
    }

    #[test]
    fn format_sql_puts_major_clauses_at_left() {
        let out = super::simple_format_sql("select * from t where x=1 and y=2 order by x");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "SELECT *");
        assert_eq!(lines[1], "FROM t");
        assert_eq!(lines[2], "WHERE x=1");
        assert_eq!(lines[3], "  AND y=2");
        assert_eq!(lines[4], "ORDER BY x");
    }

    #[test]
    fn format_sql_indents_subquery() {
        let out = super::simple_format_sql(
            "select * from t where id in (select id from u) and x=1",
        );
        assert!(
            out.contains("WHERE id in (\n  SELECT id\n  FROM u\n)"),
            "{out}"
        );
        assert!(!out.contains("\n\nSELECT id"), "{out}");
    }

    #[test]
    fn format_sql_preserves_comments() {
        let trailing =
            super::simple_format_sql("select id, name -- 主键\nfrom t\nwhere x=1;");
        assert!(trailing.contains("-- 主键"), "{trailing}");

        let standalone = super::simple_format_sql("select a\n-- standalone\nfrom t");
        assert!(
            standalone.lines().any(|line| line.trim() == "-- standalone"),
            "{standalone}"
        );
    }

    #[test]
    fn format_sql_preserves_block_comment_newlines() {
        let out = super::simple_format_sql("select a /* line1\nline2 */ from t");
        assert!(out.contains("line1\nline2"), "{out}");
    }

    #[test]
    fn format_sql_puts_set_at_top_level_without_blank_lines() {
        let out = super::simple_format_sql("set @a=1; select 1;");
        assert!(out.starts_with("SET @a=1;"), "{out}");
        assert!(out.contains("\nSELECT 1;"), "{out}");
        assert!(!out.contains("\n\n"), "不应自动加空行: {out}");
    }

    #[test]
    fn format_sql_keeps_prepare_statement_together() {
        let out = super::simple_format_sql(
            "prepare stmt1 from @sql1;\nprepare stmt2 from @sql2;\nexecute stmt1;\nexecute stmt2;",
        );
        assert!(out.contains("PREPARE stmt1 from @sql1;"), "{out}");
        assert!(out.contains("PREPARE stmt2 from @sql2;"), "{out}");
        assert!(out.contains("\nEXECUTE stmt1;"), "{out}");
        assert!(!out.contains("\n\n"), "{out}");
    }

    #[test]
    fn format_create_table_keeps_semicolon_and_uppercases_keywords() {
        let out = super::simple_format_sql(
            "create table t (id bigint primary key, name varchar(32) not null) engine=innodb comment='x';",
        );
        assert!(out.starts_with("CREATE TABLE t ("), "{out}");
        assert!(out.contains("PRIMARY KEY"), "{out}");
        assert!(out.contains("NOT NULL"), "{out}");
        assert!(out.trim_end().ends_with(';'), "结尾分号不能丢: {out}");
        assert!(out.contains("ENGINE=innodb"), "{out}");
    }

    #[test]
    fn format_sql_preserves_existing_blank_lines() {
        let statements = super::simple_format_sql("select 1;\n\nselect 2;");
        assert!(statements.contains("\n\nSELECT 2;"), "{statements}");

        let prepare = super::simple_format_sql("prepare s from @q;\n\nexecute s;");
        assert!(prepare.contains(";\n\nEXECUTE s;"), "{prepare}");
    }

    #[test]
    fn format_sql_preserves_multiple_blank_lines() {
        let out = super::simple_format_sql("select 1;\n\n\nselect 2;");
        assert!(out.contains("SELECT 1;\n\n\nSELECT 2;"), "{out}");
    }

    #[test]
    fn format_sql_does_not_insert_blank_between_comments() {
        let out = super::simple_format_sql("-- c1\n-- c2\nselect 1");
        assert!(out.contains("-- c1\n-- c2"), "{out}");
        assert!(!out.contains("-- c1\n\n-- c2"), "不应凭空加空行: {out}");
    }

    #[test]
    fn format_sql_preserves_blank_between_comments() {
        let out = super::simple_format_sql("-- c1\n\n-- c2\nselect 1");
        assert!(out.contains("-- c1\n\n-- c2"), "原文空行应保留: {out}");
    }

    #[test]
    fn format_mongo_keeps_multiple_statements_separate() {
        let out = super::format_mongo_command(
            "db.recs_platform_flow.distinct('paymentChannel');\n\ndb.recon_result.distinct('platformMerchant');\n\n\ndb.recs_platform_flow.distinct('paymentMerchant');",
        );
        assert!(out.contains("db.recs_platform_flow.distinct(\"paymentChannel\");"), "{out}");
        assert!(out.contains("db.recon_result.distinct(\"platformMerchant\");"), "{out}");
        assert!(out.contains("db.recs_platform_flow.distinct(\"paymentMerchant\");"), "{out}");
        // 原文 1 个空行 → 输出 1 个空行；2 个空行 → 2 个空行
        assert!(out.contains(";\n\ndb.recon_result"), "{out}");
        assert!(out.contains(";\n\n\ndb.recs_platform_flow"), "{out}");
    }

    #[test]
    fn format_mongo_aligns_closing_brace_with_call() {
        let out = super::format_mongo_command(
            "db.st_cleaned_disbursement_result.deleteMany({\n    \"paymentChannel\": \"NG_PALMPAY\"\n  })",
        );
        assert_eq!(
            out,
            "db.st_cleaned_disbursement_result.deleteMany({ paymentChannel: \"NG_PALMPAY\" })"
        );
    }

    #[test]
    fn format_mongo_indents_chained_methods() {
        let out = super::format_mongo_command(
            "db.c.find({'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa':1,'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbb':2}).sort({b:-1})",
        );
        assert!(
            out.contains("\n})\n  .sort({ b: -1 })"),
            "{out}"
        );
    }

    #[test]
    fn format_sql_splits_select_columns() {
        let out = super::simple_format_sql("select a, b, c from t");
        assert_eq!(out, "SELECT\n  a,\n  b,\n  c\nFROM t");
    }

    #[test]
    fn format_sql_splits_select_columns_with_comment() {
        let out = super::simple_format_sql("select a,\n-- c\n b from t");
        assert!(out.contains("\n  -- c\n  b\n"), "{out}");
    }

    #[test]
    fn format_sql_keeps_distinct_on_select_line() {
        let out = super::simple_format_sql("select distinct a, b from t");
        assert!(out.starts_with("SELECT DISTINCT\n  a,\n  b\nFROM t"), "{out}");
    }

    #[test]
    fn format_sql_formats_derived_table_subquery() {
        let out = super::simple_format_sql(
            "select a,b from (select a,b from t where x=1) t where t.a=1",
        );
        assert!(
            out.contains("FROM (\n  SELECT\n    a,\n    b\n  FROM t\n  WHERE x=1\n) t"),
            "{out}"
        );
    }

    #[test]
    fn format_sql_formats_scalar_subquery_column() {
        let out = super::simple_format_sql(
            "select (select max(x) from u) as m, a from t",
        );
        assert!(out.contains("(\n    SELECT max(x)\n    FROM u\n  ) as m"), "{out}");
    }

    #[test]
    fn format_sql_splits_long_in_list() {
        let out = super::simple_format_sql(
            "select * from t where id in ('aaaaaaaaaa','bbbbbbbbbb','cccccccccc','dddddddddd','eeeeeeeeee')",
        );
        assert!(
            out.contains("WHERE id in (\n  'aaaaaaaaaa',\n  'bbbbbbbbbb',\n  'cccccccccc',\n  'dddddddddd',\n  'eeeeeeeeee'\n)"),
            "{out}"
        );
        let short = super::simple_format_sql("select * from t where id in (1,2)");
        assert!(short.contains("in (1, 2)"), "{short}");
    }

    #[test]
    fn format_sql_splits_long_boolean_group() {
        let out = super::simple_format_sql(
            "select * from t where (a like '%1111111111%' or b like '%2222222222%' or c like '%3333333333%' or d like '%4444444444%') and f=1",
        );
        assert!(out.contains("WHERE (\n  a like '%1111111111%'"), "{out}");
        assert!(out.contains("\n  OR b like '%2222222222%'"), "{out}");
        assert!(out.contains("\n  OR d like '%4444444444%'\n)"), "{out}");
    }

    #[test]
    fn format_sql_keeps_short_boolean_group_inline() {
        let out = super::simple_format_sql("select * from t where (a=1 or b=2) and c=3");
        assert!(out.contains("WHERE (a=1 or b=2)"), "{out}");
    }

    #[test]
    fn format_mongo_aggregation_with_dollar_operators() {
        let out = super::format_mongo_command(
            "db.c.aggregate([{$match:{$and:[{a:{$ne:1}},{b:{$nin:[\"x\",\"y\"]}}]}},{$group:{_id:{x:\"$x\"},total:{$sum:{$cond:[{$eq:[\"$_id.k\",\"EQUAL\"]},\"$count\",0]}}}}])",
        );
        assert!(out.contains("$match:"), "{out}");
        assert!(out.contains("$sum:"), "{out}");
        assert!(out.contains("$cond:"), "{out}");
        assert!(out.contains("$eq:"), "{out}");
        assert!(out.contains("$nin:"), "{out}");
        assert!(out.trim_end().ends_with("])"), "{out}");
    }

    #[test]
    fn drop_index_uses_dialect_specific_syntax() {
        let table = TableRef {
            connection_id: "c".into(),
            database: Some("db".into()),
            schema: Some("public".into()),
            table: "users".into(),
            is_view: false,
        };
        let existing = vec![ExistingIndex {
            name: "idx_email".into(),
            columns: vec!["email".into()],
            unique: false,
            kind: String::new(),
            method: String::new(),
        }];
        let deleted: BTreeSet<usize> = std::iter::once(0usize).collect();
        let pg = generate_index_sql(&table, &existing, &deleted, &[], DatabaseKind::Postgres);
        assert_eq!(pg, "DROP INDEX \"public\".\"idx_email\";\n");
        let sqlite_table = TableRef {
            connection_id: "c".into(),
            database: None,
            schema: None,
            table: "users".into(),
            is_view: false,
        };
        let sqlite = generate_index_sql(&sqlite_table, &existing, &deleted, &[], DatabaseKind::Sqlite);
        assert_eq!(sqlite, "DROP INDEX IF EXISTS idx_email;\n");
        let mysql_table = TableRef {
            connection_id: "c".into(),
            database: Some("db".into()),
            schema: None,
            table: "users".into(),
            is_view: false,
        };
        let mysql = generate_index_sql(&mysql_table, &existing, &deleted, &[], DatabaseKind::MySql);
        assert_eq!(mysql, "DROP INDEX `idx_email` ON `users`;\n");
    }

    #[test]
    fn multiple_result_sets_expand_into_result_pages() {
        let mut tab = QueryTabState::new(None);
        let mut result = QueryResult::empty("");
        result.message = None;
        let make_set = |value: &str| {
            let mut row = BTreeMap::new();
            row.insert("v".to_string(), QueryCellValue::Text(value.to_string()));
            core_domain::QueryResultSet {
                columns: vec!["v".to_string()],
                rows: vec![row],
                mongo_types: HashMap::new(),
            }
        };
        result.result_sets = vec![make_set("first"), make_set("second")];
        let pushed = push_query_result_pages(&mut tab, result, "CALL p()".to_string());
        assert_eq!(pushed, 2);
        assert_eq!(tab.multi_results.len(), 2);
        assert_eq!(tab.selected_result_index, 1);
        assert_eq!(tab.multi_statements, vec!["CALL p()".to_string(), "CALL p()".to_string()]);
        let current = tab.result.as_ref().expect("latest result");
        assert_eq!(current.rows[0].get("v"), Some(&QueryCellValue::Text("second".into())));
        let first = tab.multi_results[0].as_ref().expect("first result");
        assert_eq!(first.rows[0].get("v"), Some(&QueryCellValue::Text("first".into())));
    }

    #[test]
    fn explain_sqlite_uses_query_plan() {
        let statements =
            super::exec::build_explain_statements("SELECT * FROM users", DatabaseKind::Sqlite);
        assert_eq!(statements, vec!["EXPLAIN QUERY PLAN SELECT * FROM users"]);
    }
