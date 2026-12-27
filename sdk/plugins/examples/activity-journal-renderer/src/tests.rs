use super::*;
use serde_json::Value;

#[test]
fn deliveries_follow_the_summary_in_the_right_project_in_both_views() {
    for mode in ["note", "report"] {
        let html = page(json!({
            "mode":mode,"title":"下午","timeLabel":"14:00",
            "markdown":"先做了两件事。\n\n## 相册 · 浏览\n\n修好了列表。\n\n## 报表 · 对比\n\n能对比分组了。",
            "deliveryInfo":[
                {"project":"报表","kind":"html","timeLabel":"14:36"},
                {"project":"相册","kind":"commit","timeLabel":"14:19"},
                {"project":"报表","kind":"file","timeLabel":"14:42"},
                {"project":"相册备份","kind":"file","timeLabel":"14:55"}
            ]
        }));
        let position = |value: &str| html.find(value).unwrap();
        assert!(position("修好了列表") < position("Git · 14:19"));
        assert!(position("Git · 14:19") < position("报表 · 对比"));
        assert!(position("能对比分组了") < position("HTML · 14:36"));
        assert!(position("文件 · 14:42") < position("相册备份 · 本时段交付"));
        assert_eq!(html.matches("data-session-delivery=").count(), 4);
    }
}

fn page(input: Value) -> String {
    let output: Value = serde_json::from_str(&render(&input.to_string()).unwrap()).unwrap();
    assert!(output["css"].as_str().unwrap().contains(".jr-prose"));
    output["html"].as_str().unwrap().to_owned()
}

#[test]
fn comparison_tables_keep_exact_values_and_stay_with_their_project_in_both_views() {
    let markdown = "## 组件库 · 深色模式的表单边框\n\n浅色模式不变。\n\n\
        | 深色边框 | 调整前 | 调整后 |\n\
        | --- | --- | --- |\n\
        | 默认 `--field` | `#888888` | `rgb(255 255 255 / 0.16)` |\n\
        | 悬停 `--field-hover` | `#aaaaaa` | `rgb(255 255 255 / 0.28)` |\n\n\
        高对比度仍用原色。\n\n\
        ## 任务队列 · 断网时少等一会儿\n\n\
        `retry_delay` 从 `5 s` 改为 `2 s`。目标是 `< 1 s`，还没实测。";
    for mode in ["note", "report"] {
        let html = page(json!({
            "mode":mode,"title":"今天","timeLabel":"16:30","markdown":markdown,
            "imageProjects":["组件库"],"imageInfo":[{"kind":"screenshot"}]
        }));
        let (ui, queue) = html.split_once("<h2>任务队列").unwrap();
        assert_eq!(html.matches("<table>").count(), 1);
        let (lead, comparison) = ui.split_once("<table>").unwrap();
        assert!(lead.contains("浅色模式不变。") && lead.contains("组件库 · 产物截图"));
        assert_eq!(comparison.matches("jr-swatch").count(), 4);
        let (rows, exception) = comparison.split_once("</table>").unwrap();
        assert!(rows.contains("<th>调整前</th><th>调整后</th>"));
        for (field, old, new) in [
            ("--field", "#888888", "0.16"),
            ("--field-hover", "#aaaaaa", "0.28"),
        ] {
            assert!(rows.split("</tr>").any(|row| {
                row.contains(&format!("<code>{field}</code>"))
                    && row.contains(&format!("<code>{old}</code>"))
                    && row.contains(&format!("<code>rgb(255 255 255 / {new})</code>"))
            }));
        }
        assert!(exception.contains("高对比度仍用原色。"));
        assert!(
            queue.contains("<code>retry_delay</code> 从 <code>5 s</code> 改为 <code>2 s</code>")
        );
        assert!(queue.contains("<code>&lt; 1 s</code>，还没实测。"));
    }
}

#[test]
fn measurements_in_existing_prose_and_fraction_cells_are_visual_in_both_views() {
    for mode in ["note", "report"] {
        let html = page(json!({
            "mode":mode, "title":"回顾", "timeLabel":"今天",
            "markdown":"## 项目 · 安装包变小了\n\n安装包从 `622 MiB` 降到 `21.96 MiB`，少了很多。\n\n## 排版 · 验收\n\n| 验收项 | 上轮 | 本轮 |\n| --- | --- | --- |\n| 页签计数 | 2/8 | 8/8 |"
        }));
        assert!(html.contains("<figcaption>安装包体积</figcaption>"));
        assert!(html.contains("width:3.53%"));
        assert!(html.contains("<td>2/8<span class=\"jr-track\"><span style=\"width:25.00%"));
        assert_eq!(html.matches("width:100.00%").count(), 2);
        assert!(!html.contains("data-session-image"));
    }
}

#[test]
fn speculative_or_incomparable_numbers_do_not_turn_into_charts() {
    for text in [
        "目标从 50 ms 降到 10 ms",
        "从 5 s 降到 200 ms",
        "从 12 降到 5",
        "从 1 s 降到 0.1 s 左右",
        "从 3 ms 降到 3 ms",
        "从 23 mm 降到 10 mm/s",
        "从 1.5 MB 降到 1.0 MB…",
    ] {
        assert!(figures::comparison(text).is_none(), "{text}");
    }
    for text in ["1/0", "11/2", "-3/4", "2/4<script>", "08/12/2026"] {
        assert!(figures::fraction(text).is_none());
    }
}

#[test]
fn photos_precede_charts_and_the_hint_only_describes_a_known_failure() {
    let mut input = json!({"mode":"note","title":"笔记","timeLabel":"今天",
        "markdown":"## 相册 · 压缩后\n\n效果图从 5 MB 降到 3 MB。",
        "imageProjects":["相册"],"imageInfo":[{"kind":"preview"}],"imageStatus":"outside"});
    let html = page(input.clone());
    assert!(
        html.contains("data-session-image")
            && !html.contains("jr-change")
            && !html.contains("添加图片目录")
    );
    input["imageProjects"] = json!([]);
    let html = page(input.clone());
    assert!(html.contains("添加图片目录") && html.contains("jr-change"));
    input["imageStatus"] = json!("private/path");
    assert!(!page(input).contains("private/path"));
}

#[test]
fn visual_outputs_follow_the_relevant_paragraph_in_both_views() {
    let markdown = "## 画册 · 目录和封面\n\n目录加上了页码。\n\n\
        做了**三版封面对比图**，选定夜车版，还没换上。\n\n印刷厂还没定。\n\n\
        ## 地图 · 夜间模式\n\n生成了一张插画。";
    for mode in ["note", "report"] {
        for kind in ["design", "image"] {
            let html = page(json!({
                "mode":mode, "title":"本次整理", "timeLabel":"10:54", "markdown":markdown,
                "imageProjects":["地图", "画册"],
                "imageInfo":[{"kind":"generated"},{"kind":kind,"timeLabel":"10:48"}]
            }));
            let (before, after) = html.split_once("data-session-image=\"1\"").unwrap();
            assert!(before.ends_with("还没换上。</p>\n<figure class=\"jr-image jr-output\" "));
            assert!(after.contains("10:48</figcaption></figure>"));
            assert!(after.contains("印刷厂还没定。"));
            assert!(after.contains("地图 · 生成图片"));
            assert_eq!(html.matches("data-session-image").count(), 2);
            assert!(!html.contains("本阶段产物"));
        }
        let text =
            page(json!({"mode":mode,"title":"原文","timeLabel":"10:54","markdown":markdown}));
        assert!(text.contains("三版封面对比图") && text.contains("还没换上"));
        assert!(!text.contains("data-session-image") && !text.contains("本阶段产物"));
    }
}

#[test]
fn an_earlier_design_and_a_later_result_can_share_a_project() {
    for mode in ["note", "report"] {
        let rendered = page(json!({
            "mode":mode, "title":"上午", "timeLabel":"09:00 ~ 12:00",
            "markdown":"## 相册 · 新外观\n\n先看了四款图标对比稿。\n\n正式版沿用第四款设计方案的配色。\n\n定稿还没换进应用。\n\n## 日历 · 修复登录\n\n登录恢复了。",
            "imageProjects":["相册","相册"],
            "imageInfo":[{"kind":"preview","timeLabel":"11:07"},{"kind":"design","timeLabel":"10:48"}]
        }));
        let (album, calendar) = rendered.split_once("<h2>日历").unwrap();
        let (design, result) = album.split_once("正式版沿用").unwrap();
        assert!(design.contains("相册 · 设计图 · 10:48"));
        assert!(result.contains("相册 · 效果预览 · 11:07"));
        assert_eq!(album.matches("data-session-image").count(), 2);
        assert!(!calendar.contains("data-session-image"));
    }
}

#[test]
fn two_possible_subjects_in_one_project_do_not_claim_the_same_picture() {
    let html = page(json!({
        "mode":"note","title":"上午","timeLabel":"10:54",
        "markdown":"## 画册 · 宣传材料\n\n出了海报的设计稿。\n\n还画了两款封面。",
        "imageProjects":["画册"],"imageInfo":[{"kind":"design","timeLabel":"10:48"}]
    }));
    let (before, album) = html.split_once("本阶段产物").unwrap();
    assert!(!before.contains("data-session-image"));
    assert_eq!(album.matches("data-session-image").count(), 1);
    assert!(album.contains("画册 · 设计图 · 10:48"));
}

#[test]
fn color_samples_are_bounded_and_never_evaluate_css_from_markdown() {
    for value in ["#fef", "#FAFA", "#444444", "#11111188", "rgb(1 2 3 / 15%)"] {
        assert!(literal_color(value));
    }
    for invalid in [
        "#12345",
        "#abcd; color: red",
        "rgb(300 0 1)",
        "rgb(2 3 4 / 200%)",
        "rgb(0 0 0 / -1)",
        "rgb(1 2 3); background: url(remote)",
        "rgb(0 0 0 / var(--user))",
        "rgb(1 2 3)</code><img src=x>",
    ] {
        assert!(!literal_color(invalid));
    }
    let markdown = format!(
        "`#abcdef`\n\n|颜色|\n|---|\n|`rgb(1 2 3); background: url(remote)`|\n{}",
        "|`#123456`|\n".repeat(40)
    );
    let payload = json!({"mode":"note","title":"测试","timeLabel":"上午","markdown":markdown});
    let output: Value = serde_json::from_str(&render(&payload.to_string()).unwrap()).unwrap();
    let css = output["css"].as_str().unwrap();
    let html = output["html"].as_str().unwrap();
    assert!(!css.contains("remote") && !css.contains("#abcdef"));
    assert!(css.contains("background-color: #123456;"));
    assert!(css.len() < 32 * 1024);
    assert_eq!(html.matches("jr-swatch").count(), 32);
    assert_eq!(html.matches("<code>#123456</code>").count(), 40);
}

#[test]
fn renders_markdown_without_links_or_active_content() {
    let markdown = "## 相册 · 排序\n\n- **旧照片**\n- [ ] `v2`\n\n![外部图](https://invalid.example/photo) [备注](file:///tmp/note)\n\n<img src=x onerror=alert(1)>\n\n|版本|状态|\n|---|---|\n|v2|通过|";
    let html = page(json!({"mode":"note","title":"note","timeLabel":"12:00","markdown":markdown}));
    for expected in [
        "<h2>相册 · 排序</h2>",
        "<strong>旧照片</strong>",
        "<code>v2</code>",
        "<table>",
        "☐",
        "外部图",
        "备注",
    ] {
        assert!(html.contains(expected), "{expected}");
    }
    for term in ["<input", "<img", "file:", "https:", "onerror", "活动洞察"] {
        assert!(!html.contains(term), "{term}");
    }
}

#[test]
fn report_escapes_names_and_labels_and_reuses_the_saved_facts() {
    let mut input = json!({
        "mode":"report","title":"<script>","timeLabel":"A&B","markdown":"**结论**",
        "sessionCount":10,"requestCount":8,
        "insights":{"projects":[{"name":"<相册>","sessions":6},{"name":"地点","sessions":3}],
            "unassignedSessions":1,"sessionsWithWrites":3,"sessionsWithIssues":2,
            "successfulRequests":5,"failedRequests":1,"interruptedRequests":1,"partial":true},
        "trend":[{"dateKey":"2026-12-11","timeLabel":"12:00","sessionCount":3,"requestCount":1},
                 {"dateKey":"2026-12-12","timeLabel":"12:00","sessionCount":10,"requestCount":8}]
    });
    let html = page(input.clone());
    for term in [
        "&lt;script&gt;",
        "A&amp;B",
        "6 个来自 &lt;相册&gt;",
        "3 个会话有文件写入",
        "另有 1 条状态未分类",
        "未归属项目",
        "部分来源",
        "最近 2 篇",
        "<strong>结论</strong>",
        "data-illustration",
    ] {
        assert!(html.contains(term), "{term}");
    }
    assert!(!html.contains("共尝试"));
    assert!(html.find("<strong>结论</strong>").unwrap() < html.find("个会话有文件写入").unwrap());
    input["insights"]["attemptCount"] = json!(9);
    input["insights"]["recoveredRequests"] = json!(1);
    let retried = page(input.clone());
    assert!(retried.contains("网关收到 8 条请求，其中 5 条成功、1 条失败、1 条中断"));
    assert!(retried.contains("共尝试 9 次，成功请求中有 1 条经重试恢复"));
    input["insights"] = Value::Null;
    let html = page(input.clone());
    assert!(html.contains("没有保存项目和事件明细") && !html.contains("jr-projects"));
    input["sessionCount"] = Value::Null;
    let html = page(input);
    assert!(html.contains("当时未区分") && !html.contains("jr-trend"));
}

#[test]
fn only_an_exact_project_heading_gets_the_local_illustration() {
    for mode in ["note", "report"] {
        let html = page(json!({
            "mode":mode, "title":"昨天", "timeLabel":"23:00",
            "markdown":"## 排风模型库 · 另一件事\n\n同名开头。\n\n## **排风模型** · 抽屉正面\n\n缩短了右边的斜槽。\n\n下一段。\n\n## 排风模型 · 补充\n\n<figure data-session-image=\"1\"></figure>\n\n![任意图](file:///tmp/fake.png)",
            "imageProjects":["排风模型","其他"]
        }));
        assert_eq!(html.matches("data-session-image").count(), 1);
        let (before, after) = html.split_once("data-session-image=\"0\"").unwrap();
        assert!(before.contains("缩短了右边的斜槽。"));
        assert!(after.contains("下一段。"));
        assert!(!html.contains("file:") && !html.contains("<img"));
    }
}

#[test]
fn screenshots_show_the_stage_and_time_even_when_a_project_heading_is_missing() {
    for mode in ["note", "report"] {
        let html = page(json!({
            "mode":mode,"title":"本次整理","timeLabel":"10:30",
            "markdown":"## 排风模型 · 抽屉\n\n右侧斜槽往下挪了。\n\n第二段。",
            "imageProjects":["排风模型", "相册<script>"],
            "imageInfo":[{"kind":"stl","timeLabel":"09:42"},{"kind":"screenshot","timeLabel":"10:06"}]
        }));
        assert_eq!(html.matches("data-session-image=").count(), 2);
        let (before, after) = html.split_once("排风模型 · STL 模型预览 · 09:42").unwrap();
        assert!(before.contains("右侧斜槽往下挪了。"));
        assert!(after.starts_with("</figcaption></figure>"));
        assert!(after.contains("第二段。"));
        assert!(
            after
                .split_once("本阶段产物")
                .unwrap()
                .1
                .contains("相册&lt;script&gt; · 产物截图 · 10:06")
        );
        assert!(!html.contains("<script>"));
    }
}

#[test]
fn a_picture_follows_the_only_matching_topic_in_a_repeated_project() {
    for mode in ["note", "report"] {
        let html = page(json!({
            "mode":mode,"title":"下午","timeLabel":"14:45",
            "markdown":"## 编辑器 · 记忆同步\n\n还在讨论。\n\n## 编辑器 · 合并目录\n\n截图里的十行合成了一行。\n\n还能展开子目录。\n\n## 地图 · 截图对比\n\n改了路线颜色。",
            "imageProjects":["地图","编辑器"],
            "imageInfo":[{"kind":"screenshot"},{"kind":"image"}]
        }));
        let (before, after) = html.split_once("data-session-image=\"1\"").unwrap();
        assert!(before.contains("截图里的十行合成了一行。"));
        assert!(after.contains("还能展开子目录。"));
        assert!(after.contains("data-session-image=\"0\""));
        assert_eq!(html.matches("data-session-image=").count(), 2);
        assert!(!html.contains("本阶段产物"));
    }
}

#[test]
fn ambiguous_pictures_are_kept_separate_from_unrelated_topics() {
    for text in ["两个目录。", "两份截图。"] {
        let html = page(json!({
            "mode":"note","title":"昨天","timeLabel":"14:45",
            "markdown":format!("## 编辑器 · 甲\n\n{text}\n\n## 编辑器 · 乙\n\n{text}\n\n> ## 编辑器 · 截图\n\n```\n截图\n```"),
            "imageProjects":["编辑器"], "imageInfo":[{"kind":"screenshot"}]
        }));
        let (before, after) = html.split_once("本阶段产物").unwrap();
        assert!(!before.contains("data-session-image"));
        assert_eq!(after.matches("data-session-image=").count(), 1);
    }
}

#[test]
fn project_names_are_resolved_only_when_unique() {
    for mode in ["report", "note"] {
        let mut input = json!({"mode":mode,"title":"昨天","timeLabel":"12:00",
            "markdown":"## MyApp · 标志\n\n定了图标。\n\n## 工具 · 导出\n\n表格改好了。",
            "imageProjects":["my-app"],
            "imageInfo":[{"kind":"design"}],
            "deliveryInfo":[{"project":"my-app","kind":"commit","timeLabel":"11:10"}]
        });
        let html = page(input.clone());
        let (_, other) = html.split_once("工具 · 导出").unwrap();
        assert!(!other.contains("data-session-") && html.matches("data-session-").count() == 2);
        input["projectNames"] = json!(["my_app", "my-app", "工具"]);
        let ambiguous = page(input);
        assert!(
            ambiguous
                .split_once("工具 · 导出")
                .unwrap()
                .1
                .contains("my-app · 本时段交付")
        );
        assert!(ambiguous.contains("本阶段产物"));
    }
}

#[test]
fn condensed_ratios_form_one_table_without_repeating_the_prose_or_moving_deliveries() {
    for mode in ["note", "report"] {
        let html = page(json!({
            "mode":mode,"title":"检查","timeLabel":"傍晚",
            "markdown":"## 相册 · 修复离线加载\n\n列表先显示小图。相册加载从 1/8 提升到 8/8，原来的 4 个相册从 0/4 到 4/4；离线预览 2/8→7/8，原图仍为 16/16。只试了两种设备。\n\n## 地图 · 检查\n\n只读模式。",
            "deliveryInfo":[{"project":"相册","kind":"html","timeLabel":"15:32"}]
        }));
        let (album, map) = html.split_once("<h2>地图").unwrap();
        let (prefix, rest) = album.split_once("<table>").unwrap();
        let (table, suffix) = rest.split_once("</table>").unwrap();
        assert!(prefix.ends_with("<p>列表先显示小图。</p>"));
        assert_eq!(table.matches("jr-track").count(), 8);
        assert_eq!(table.matches("16/16").count(), 2);
        assert!(table.contains("原来的 4 个相册") && table.contains("<td>0/4<"));
        assert!(suffix.starts_with("<p>只试了两种设备。</p>"));
        assert_eq!(album.matches("离线预览").count(), 1);
        assert!(suffix.contains("data-session-delivery") && !map.contains("data-session-delivery"));
    }
}

#[test]
fn dimensions_keep_raw_values_and_later_qualifications_in_both_views() {
    for mode in ["note", "report"] {
        let html = page(json!({
            "mode":mode, "title":"进展", "timeLabel":"今天",
            "markdown":"## 相册 · 两种尺寸\n\n先保留图标。左右内边距 2.5→4.0 px，间隙 1→2，缩略图 16 px→24 px；高度不变。平板还没试。"
        }));
        assert!(html.contains("<p>先保留图标。</p><table>"));
        assert!(html.contains("<td>左右内边距</td><td>2.5</td><td>4.0 px</td>"));
        assert!(html.contains("<td>间隙</td><td>1</td><td>2</td>"));
        assert!(html.contains("<td>缩略图</td><td>16 px</td><td>24 px</td>"));
        assert!(html.contains("</table><p>高度不变。平板还没试。</p>"));
    }
}

#[test]
fn speculative_incomplete_ambiguous_or_formatted_scores_stay_prose() {
    for text in [
        "计划将头像从 1/8 提升到 8/8，封面从 1/4 到 4/4。",
        "封面 1/8→9/8，头像 1/4→4/4。",
        "背景 2→4，边距 3→5。",
        "拟将背景 2→4 px，边距 3→5。",
        "背景 2→4 mm，边距 3→5 px。",
        "背景 2 px→4 mm，边距 3→5。",
        "背景 2→4 px，边距 3→5 px 待确认。",
        "背景 2→4 px，边距 3→5，后来取消。",
        "背景 2→4 px，**边距** 3→5 px。",
        "封面 1/8→8/16，头像 1/4→4/4。",
        "封面 1/8→8/8，头像 1/4→4/4（待确认）。",
        "封面 1/8→8/8，**头像** 1/4→4/4。",
        "封面 1/8→8/8，另有两幅图。",
        "`封面 1/8→8/8，头像 1/4→4/4。`",
    ] {
        let html = page(json!({"mode":"note","title":"核对","timeLabel":"15:30","markdown":text}));
        assert!(!html.contains("<table>"), "{text}");
    }
}
