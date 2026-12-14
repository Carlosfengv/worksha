use super::*;
use serde_json::Value;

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
