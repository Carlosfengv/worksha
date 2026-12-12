use super::*;
use serde_json::Value;

fn page(input: Value) -> String {
    let output: Value = serde_json::from_str(&render(&input.to_string()).unwrap()).unwrap();
    assert!(output["css"].as_str().unwrap().contains(".jr-prose"));
    output["html"].as_str().unwrap().to_owned()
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
