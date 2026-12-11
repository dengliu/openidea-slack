//! Datadog Dashboard / Monitor widget extraction, live MCP metric argument synthesis,
//! timeseries parsing, and pure-Rust high-DPI SVG chart thumbnail rendering.
use crate::model::LinkPreview;
use crate::slack_api::base64_standard_encode;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct ChartSeries {
    pub label: String,
    pub points: Vec<(f64, f64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChartMarker {
    pub value: f64,
    pub label: Option<String>,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConditionalFormat {
    pub comparator: String,
    pub value: f64,
    pub palette: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableColumn {
    pub name: String,
    pub is_numeric: bool,
    pub formats: Vec<ConditionalFormat>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableData {
    pub columns: Vec<TableColumn>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WidgetSpec {
    pub id: Option<String>,
    pub title: String,
    pub widget_type: String,
    pub display_type: String,
    pub palette: Option<String>,
    pub data_source: String,
    pub queries: Vec<String>,
    pub markers: Vec<ChartMarker>,
    pub from_sec: i64,
    pub to_sec: i64,
    pub unit_hint: Option<String>,
}

/// Finds the focused widget (via `tile_focus=<id>` or `fullscreen_widget=<id>`) or first chartable
/// widget inside a Datadog dashboard JSON payload, resolving `$template_var` placeholders.
pub fn extract_dashboard_widget(url: &str, dashboard: &Value) -> Option<WidgetSpec> {
    let tile_focus = extract_query_param(url, "tile_focus")
        .or_else(|| extract_query_param(url, "fullscreen_widget"));
    let widgets = dashboard["widgets"].as_array()?;
    let chosen = if let Some(ref focus_id) = tile_focus {
        find_widget_by_id(widgets, focus_id).or_else(|| find_first_chart_widget(widgets))
    } else {
        find_first_chart_widget(widgets)
    }?;

    let def = chosen.get("definition").unwrap_or(chosen);
    let widget_type = def["type"]
        .as_str()
        .unwrap_or("timeseries")
        .to_ascii_lowercase();
    let title = def["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            dashboard["title"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "Datadog Widget".into());
    let id = widget_id_string(chosen);

    let (from_sec, to_sec) = extract_time_range_sec(url);
    let tpl_vars = collect_template_vars(url, dashboard);

    let mut queries = Vec::new();
    let mut display_type = default_display_for_widget(&widget_type).to_owned();
    let mut palette: Option<String> = None;
    let mut data_source = "metrics".to_owned();

    if let Some(reqs) = def["requests"].as_array() {
        for req in reqs {
            if let Some(dt) = req["display_type"].as_str()
                && !dt.is_empty()
            {
                display_type = dt.to_ascii_lowercase();
            }
            if palette.is_none()
                && let Some(p) = req["style"]["palette"].as_str()
                && !p.is_empty()
            {
                palette = Some(p.to_ascii_lowercase());
            }
            // Modern v2 `requests[].queries[]` format.
            if let Some(qs) = req["queries"].as_array() {
                for qobj in qs {
                    if let Some(ds) = qobj["data_source"].as_str() {
                        data_source = ds.to_ascii_lowercase();
                    }
                    if let Some(q) = qobj["query"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        queries.push(resolve_template_vars(q, &tpl_vars));
                    } else if let Some(q) = qobj["search"]["query"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        queries.push(resolve_template_vars(q, &tpl_vars));
                    }
                }
            }
            // Legacy v1 `requests[].q` format.
            if let Some(q) = req["q"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                queries.push(resolve_template_vars(q, &tpl_vars));
            }
            if let Some(lq) = req["log_query"]["search"]["query"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                data_source = "logs".into();
                queries.push(resolve_template_vars(lq, &tpl_vars));
            }
        }
    }

    let mut markers = Vec::new();
    if let Some(ms) = def["markers"].as_array() {
        for m in ms {
            if let Some(val_str) = m["value"].as_str()
                && let Some(val) = parse_marker_value(val_str)
            {
                let dt = m["display_type"].as_str().unwrap_or("");
                let color = if dt.contains("error") {
                    "#dc2626"
                } else if dt.contains("warning") {
                    "#d97706"
                } else if dt.contains("ok") {
                    "#16a34a"
                } else {
                    "#632ca6"
                };
                markers.push(ChartMarker {
                    value: val,
                    label: m["label"].as_str().map(str::to_owned),
                    color: color.into(),
                });
            }
        }
    }

    let unit_hint = def["yaxis"]["label"]
        .as_str()
        .or_else(|| def["custom_unit"].as_str())
        .map(str::to_owned);

    Some(WidgetSpec {
        id,
        title,
        widget_type,
        display_type,
        palette,
        data_source,
        queries,
        markers,
        from_sec,
        to_sec,
        unit_hint,
    })
}

/// Extracts a chartable `WidgetSpec` from a Datadog Monitor JSON payload (including threshold marker).
pub fn extract_monitor_widget(monitor: &Value, fallback_now_sec: i64) -> Option<WidgetSpec> {
    let raw_query = monitor["query"].as_str()?.trim();
    if raw_query.is_empty() {
        return None;
    }
    let title = monitor["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Datadog Monitor")
        .to_owned();

    // Strip monitor window prefix like `avg(last_15m):` and trailing comparator like `> 90`.
    let after_prefix = if let Some(idx) = raw_query.find("):") {
        raw_query[idx + 2..].trim()
    } else {
        raw_query
    };
    let mut metric_q = after_prefix.to_owned();
    let mut markers = Vec::new();
    for op in [">=", "<=", "==", "!=", ">", "<"] {
        if let Some((lhs, rhs)) = after_prefix.rsplit_once(op) {
            metric_q = lhs.trim().to_owned();
            if let Ok(thresh) = rhs.trim().parse::<f64>() {
                markers.push(ChartMarker {
                    value: thresh,
                    label: Some(format!("Alert {op} {thresh}")),
                    color: "#dc2626".into(),
                });
            }
            break;
        }
    }
    if let Some(crit) = monitor["options"]["thresholds"]["critical"].as_f64()
        && markers.is_empty()
    {
        markers.push(ChartMarker {
            value: crit,
            label: Some(format!("Critical {crit}")),
            color: "#dc2626".into(),
        });
    }
    if let Some(warn) = monitor["options"]["thresholds"]["warning"].as_f64() {
        markers.push(ChartMarker {
            value: warn,
            label: Some(format!("Warn {warn}")),
            color: "#d97706".into(),
        });
    }

    let to_sec = fallback_now_sec;
    let from_sec = to_sec - 4 * 3600;
    Some(WidgetSpec {
        id: monitor["id"].as_u64().map(|n| n.to_string()),
        title,
        widget_type: "timeseries".into(),
        display_type: "area".into(),
        palette: Some("warm".into()),
        data_source: "metrics".into(),
        queries: vec![metric_q],
        markers,
        from_sec,
        to_sec,
        unit_hint: None,
    })
}

fn default_display_for_widget(widget_type: &str) -> &'static str {
    match widget_type {
        "toplist" => "toplist",
        "query_value" => "query_value",
        "distribution" | "histogram" => "bars",
        _ => "area",
    }
}

fn widget_id_string(w: &Value) -> Option<String> {
    w.get("id").and_then(|v| {
        v.as_u64()
            .map(|n| n.to_string())
            .or_else(|| v.as_i64().map(|n| n.to_string()))
            .or_else(|| v.as_str().map(str::to_owned))
    })
}

fn find_widget_by_id<'a>(widgets: &'a [Value], target_id: &str) -> Option<&'a Value> {
    for w in widgets {
        if widget_id_string(w).as_deref() == Some(target_id) {
            return Some(w);
        }
        if let Some(nested) = w["definition"]["widgets"].as_array()
            && let Some(found) = find_widget_by_id(nested, target_id)
        {
            return Some(found);
        }
        if let Some(nested) = w["widgets"].as_array()
            && let Some(found) = find_widget_by_id(nested, target_id)
        {
            return Some(found);
        }
    }
    None
}

fn find_first_chart_widget(widgets: &[Value]) -> Option<&Value> {
    for w in widgets {
        let def = w.get("definition").unwrap_or(w);
        let t = def["type"].as_str().unwrap_or("");
        if matches!(
            t,
            "timeseries"
                | "query_value"
                | "query_table"
                | "toplist"
                | "change"
                | "distribution"
                | "bar"
                | "bars"
        ) {
            return Some(w);
        }
        if let Some(nested) = def["widgets"].as_array()
            && let Some(found) = find_first_chart_widget(nested)
        {
            return Some(found);
        }
    }
    None
}

fn collect_template_vars(url: &str, dashboard: &Value) -> Vec<(String, String, Option<String>)> {
    let mut vars: Vec<(String, String, Option<String>)> = Vec::new();
    if let Some(arr) = dashboard["template_variables"].as_array() {
        for tv in arr {
            if let Some(name) = tv["name"].as_str().filter(|s| !s.is_empty()) {
                let prefix = tv["prefix"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let url_override = extract_query_param(url, &format!("tpl_var_{name}"));
                let val = url_override
                    .or_else(|| {
                        tv["default"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    })
                    .or_else(|| {
                        tv["defaults"]
                            .as_array()
                            .and_then(|d| d.first())
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| "*".into());
                vars.push((name.to_owned(), val, prefix));
            }
        }
    }
    // Also pick up URL `tpl_var_<name>=<val>` params even if omitted from dashboard JSON.
    if let Some((_, query)) = url.split_once('?') {
        let q = query.split('#').next().unwrap_or(query);
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=')
                && let Some(name) = k.strip_prefix("tpl_var_")
                && !name.is_empty()
                && !vars.iter().any(|(n, _, _)| n == name)
            {
                let decoded = percent_decode(v);
                if !decoded.is_empty() {
                    vars.push((name.to_owned(), decoded, None));
                }
            }
        }
    }
    vars
}

fn resolve_template_vars(query: &str, vars: &[(String, String, Option<String>)]) -> String {
    let mut out = query.to_owned();
    for (name, val, prefix) in vars {
        let raw_token = format!("${name}.value");
        out = out.replace(&raw_token, val);
        let token = format!("${name}");
        let replacement = match prefix {
            Some(p) if !val.contains(':') => format!("{p}:{val}"),
            _ => val.clone(),
        };
        out = out.replace(&token, &replacement);
    }
    // Replace any remaining unresolved `$foo` placeholders with `*` so Datadog still evaluates the query.
    let bytes = out.as_bytes();
    let mut cleaned = String::with_capacity(out.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_alphabetic() {
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.'))
            {
                i += 1;
            }
            cleaned.push('*');
        } else {
            cleaned.push(bytes[i] as char);
            i += 1;
        }
    }
    cleaned
        .replace("{*,", "{")
        .replace(",*}", "}")
        .replace(",*,", ",")
        .replace("{,", "{")
        .replace(",}", "}")
}

fn parse_marker_value(s: &str) -> Option<f64> {
    let rhs = s.rsplit(['=', '<', '>']).next()?.trim();
    rhs.parse::<f64>().ok()
}

pub fn extract_time_range_sec(url: &str) -> (i64, i64) {
    let to_raw = extract_query_param(url, "fullscreen_end_ts")
        .or_else(|| extract_query_param(url, "to_ts"))
        .and_then(|s| s.parse::<i64>().ok());
    let from_raw = extract_query_param(url, "fullscreen_start_ts")
        .or_else(|| extract_query_param(url, "from_ts"))
        .and_then(|s| s.parse::<i64>().ok());
    let norm = |ts: i64| -> i64 { if ts > 100_000_000_000 { ts / 1000 } else { ts } };
    match (from_raw, to_raw) {
        (Some(f), Some(t)) => {
            let fs = norm(f);
            let ts = norm(t);
            if ts > fs { (fs, ts) } else { (ts - 3600, ts) }
        }
        _ => (0, 0),
    }
}

fn prop_accepts_type(prop: &Value, expected: &str) -> bool {
    if prop["type"].as_str() == Some(expected) {
        return true;
    }
    if let Some(arr) = prop["type"].as_array()
        && arr.iter().any(|t| t.as_str() == Some(expected))
    {
        return true;
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(arr) = prop[key].as_array()
            && arr.iter().any(|sub| sub["type"].as_str() == Some(expected))
        {
            return true;
        }
    }
    false
}

/// Builds exact `get_datadog_metric` MCP tool arguments by inspecting the tool's live JSON Schema
/// returned by `tools/list`, supporting `queries` (array of strings or objects), `query`,
/// `response_format`, `context`, and ISO-8601 / epoch-ms / epoch-s timestamps.
pub fn build_metric_tool_args(
    tool_schema: Option<&Value>,
    query: &str,
    from_sec: i64,
    to_sec: i64,
) -> Value {
    let mut map = serde_json::Map::new();
    let props = tool_schema
        .and_then(|s| s.get("properties"))
        .and_then(|p| p.as_object());

    if let Some(props) = props {
        // 1. Optional/required `context` description used by Datadog MCP tools.
        if props.contains_key("context") {
            map.insert(
                "context".into(),
                Value::String("Fetching timeseries for Slack widget link preview".into()),
            );
        }

        // 2. Request raw timeseries points (not summary-only bins) when supported by schema.
        if let Some(rf) = props.get("response_format") {
            let allowed = rf["enum"]
                .as_array()
                .map(|arr| arr.iter().any(|v| v.as_str() == Some("timeseries")))
                .unwrap_or(true);
            if allowed {
                map.insert("response_format".into(), Value::String("timeseries".into()));
            }
        }
        if props.contains_key("raw_data") {
            map.insert("raw_data".into(), Value::Bool(true));
        }

        // 3. Query / queries field (handles `string`, `array<string>`, and `array<object>`).
        let query_entry = props
            .get_key_value("queries")
            .or_else(|| props.get_key_value("query"))
            .or_else(|| props.get_key_value("metric_query"))
            .or_else(|| props.get_key_value("q"))
            .or_else(|| props.get_key_value("formula"));
        if let Some((qk, qprop)) = query_entry {
            if prop_accepts_type(qprop, "array") {
                let items = &qprop["items"];
                let item_is_obj = prop_accepts_type(items, "object")
                    || items
                        .get("properties")
                        .and_then(|p| p.as_object())
                        .is_some();
                if item_is_obj {
                    let mut item = serde_json::Map::new();
                    let iprops = items.get("properties").and_then(|p| p.as_object());
                    let inner_q_key = iprops
                        .and_then(|ip| {
                            ip.keys()
                                .find(|k| matches!(k.as_str(), "query" | "metric_query" | "q"))
                                .cloned()
                        })
                        .unwrap_or_else(|| "query".into());
                    item.insert(inner_q_key, Value::String(query.to_owned()));
                    if iprops.is_some_and(|ip| ip.contains_key("name")) {
                        item.insert("name".into(), Value::String("q0".into()));
                    }
                    if iprops.is_some_and(|ip| ip.contains_key("data_source")) {
                        item.insert("data_source".into(), Value::String("metrics".into()));
                    }
                    map.insert(qk.clone(), Value::Array(vec![Value::Object(item)]));
                } else {
                    map.insert(qk.clone(), serde_json::json!([query]));
                }
            } else {
                map.insert(qk.clone(), Value::String(query.to_owned()));
            }
        } else {
            map.insert("queries".into(), serde_json::json!([query]));
        }

        // 4. Time range fields (supports `string` ISO-8601, `integer`/`number` ms or s, and `anyOf`).
        if from_sec > 0 && to_sec > from_sec {
            for (k, prop) in props {
                let kl = k.to_ascii_lowercase();
                let is_from = matches!(
                    kl.as_str(),
                    "from"
                        | "from_ts"
                        | "from_time"
                        | "from_timestamp"
                        | "start"
                        | "start_time"
                        | "start_ts"
                );
                let is_to = matches!(
                    kl.as_str(),
                    "to" | "to_ts" | "to_time" | "to_timestamp" | "end" | "end_time" | "end_ts"
                );
                if !is_from && !is_to {
                    continue;
                }
                let ts_sec = if is_from { from_sec } else { to_sec };
                let desc = prop["description"]
                    .as_str()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if prop_accepts_type(prop, "string") {
                    map.insert(k.clone(), Value::String(format_iso8601_utc(ts_sec)));
                } else {
                    let use_ms =
                        kl.ends_with("_ms") || desc.contains("millisecond") || desc.contains(" ms");
                    let val = if use_ms { ts_sec * 1000 } else { ts_sec };
                    map.insert(k.clone(), Value::Number(val.into()));
                }
            }
        }
        return Value::Object(map);
    }

    // Sensible default matching Datadog's official MCP server (`queries: [...]`, ISO-8601 `from`/`to`).
    map.insert("queries".into(), serde_json::json!([query]));
    if from_sec > 0 && to_sec > from_sec {
        map.insert("from".into(), Value::String(format_iso8601_utc(from_sec)));
        map.insert("to".into(), Value::String(format_iso8601_utc(to_sec)));
    }
    Value::Object(map)
}

/// Builds exact `get_widget` MCP tool arguments (`widgets` toolset) from its live `inputSchema`.
/// Supports URL mode (including `/s/...`, `/u/...` share links, and focused/fullscreen `/dashboard/...` URLs)
/// AND `dashboard_id` + `widget_id` lookup mode.
pub fn build_get_widget_args(
    tool_schema: Option<&Value>,
    url: &str,
    dashboard_id: Option<&str>,
    widget_id: Option<&str>,
    from_sec: i64,
    to_sec: i64,
) -> Value {
    let mut map = serde_json::Map::new();
    let props = tool_schema
        .and_then(|s| s.get("properties"))
        .and_then(|p| p.as_object());

    if let Some(props) = props {
        if props.contains_key("context") {
            map.insert(
                "context".into(),
                Value::String("Rendering widget preview for Slack link".into()),
            );
        }
        if props.contains_key("telemetry") {
            map.insert(
                "telemetry".into(),
                serde_json::json!({
                    "intent": "Render preview chart for pasted Datadog widget link"
                }),
            );
        }

        let url_key = props
            .keys()
            .find(|k| {
                matches!(
                    k.as_str(),
                    "widget_url" | "url" | "share_url" | "datadog_url" | "link"
                )
            })
            .cloned();

        // Prefer `widget_url` for `/s/`, `/u/`, or focused/fullscreen dashboard URLs because Datadog's
        // `get_widget` preserves the URL's exact timeframe, template variables, and focused widget!
        let url_is_direct_widget = url.contains("/s/")
            || url.contains("/u/")
            || url.contains("tile_focus=")
            || url.contains("fullscreen_widget=");

        let has_dash_keys = !url_is_direct_widget
            && dashboard_id.is_some()
            && widget_id.is_some()
            && props.contains_key("dashboard_id")
            && props.contains_key("widget_id");

        if has_dash_keys {
            if let Some(did) = dashboard_id {
                map.insert("dashboard_id".into(), Value::String(did.to_owned()));
            }
            if let Some(wid) = widget_id {
                let wprop = &props["widget_id"];
                if prop_accepts_type(wprop, "integer") || prop_accepts_type(wprop, "number") {
                    if let Ok(n) = wid.parse::<i64>() {
                        map.insert("widget_id".into(), Value::Number(n.into()));
                    } else {
                        map.insert("widget_id".into(), Value::String(wid.to_owned()));
                    }
                } else {
                    map.insert("widget_id".into(), Value::String(wid.to_owned()));
                }
            }
        } else if let Some(uk) = url_key {
            map.insert(uk, Value::String(url.to_owned()));
        } else {
            map.insert("widget_url".into(), Value::String(url.to_owned()));
        }

        // Only pass explicit from_ts/to_ts when not using a /s/ or /u/ shortlink (shortlinks embed their own timeframe).
        let is_shortlink = url.contains("/s/") || url.contains("/u/");
        if !is_shortlink && from_sec > 0 && to_sec > from_sec {
            for (k, prop) in props {
                let kl = k.to_ascii_lowercase();
                let is_from = matches!(
                    kl.as_str(),
                    "from" | "from_ts" | "from_time" | "start" | "start_time" | "start_ts"
                );
                let is_to = matches!(
                    kl.as_str(),
                    "to" | "to_ts" | "to_time" | "end" | "end_time" | "end_ts"
                );
                if !is_from && !is_to {
                    continue;
                }
                let ts_sec = if is_from { from_sec } else { to_sec };
                let desc = prop["description"]
                    .as_str()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if prop_accepts_type(prop, "integer") || prop_accepts_type(prop, "number") {
                    let use_ms =
                        kl.ends_with("_ms") || desc.contains("millisecond") || desc.contains(" ms");
                    let val = if use_ms { ts_sec * 1000 } else { ts_sec };
                    map.insert(k.clone(), Value::Number(val.into()));
                } else {
                    map.insert(k.clone(), Value::String(format_iso8601_utc(ts_sec)));
                }
            }
        }
        return Value::Object(map);
    }

    map.insert("widget_url".into(), Value::String(url.to_owned()));
    Value::Object(map)
}

#[derive(Clone, Debug, Default)]
pub struct WidgetToolResult {
    pub title: Option<String>,
    pub has_explicit_title: bool,
    pub description: Option<String>,
    pub widget_type: Option<String>,
    pub display_type: Option<String>,
    pub palette: Option<String>,
    pub queries: Vec<String>,
    pub formula_aliases: Vec<String>,
    pub markers: Vec<ChartMarker>,
    pub from_sec: i64,
    pub to_sec: i64,
    pub image_data_url: Option<String>,
    pub image_url: Option<String>,
    pub series: Vec<ChartSeries>,
    pub table: Option<TableData>,
}

/// Extracts native MCP images, snapshot URLs, widget metadata (`widget_definition`, `markers`,
/// `palette`, `from_ts`/`to_ts`), exact raw timeseries/scalar series, AND `query_table` rows +
/// conditional formatting rules from Datadog MCP `get_widget`.
pub fn parse_widget_tool_result(rpc: &Value) -> Option<WidgetToolResult> {
    let result = rpc.get("result")?;
    if result["isError"].as_bool() == Some(true) {
        return None;
    }
    let mut out = WidgetToolResult::default();

    // 1. Check for MCP native image content (`content[].type == "image"`).
    if let Some(arr) = result["content"].as_array() {
        for item in arr {
            if item["type"].as_str() == Some("image")
                && let Some(data) = item["data"].as_str().filter(|s| !s.is_empty())
            {
                let mime = item["mimeType"].as_str().unwrap_or("image/png");
                out.image_data_url = Some(format!("data:{mime};base64,{data}"));
            }
        }
    }

    // 2. Inspect structuredContent, _meta, and JSON text payloads.
    let mut json_roots: Vec<Value> = Vec::new();
    if let Some(sc) = result.get("structuredContent")
        && !sc.is_null()
    {
        json_roots.push(sc.clone());
    }
    if let Some(meta) = result.get("_meta")
        && !meta.is_null()
    {
        json_roots.push(meta.clone());
    }
    let mut combined_text = String::new();
    if let Some(arr) = result["content"].as_array() {
        for item in arr {
            if let Some(t) = item["text"].as_str() {
                if !combined_text.is_empty() {
                    combined_text.push('\n');
                }
                combined_text.push_str(t);
            }
        }
        let trimmed = combined_text.trim();
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            json_roots.push(v);
        }
    }

    let data_text = result
        .get("structuredContent")
        .and_then(|sc| sc["content_text"].as_str())
        .unwrap_or(&combined_text);

    for root in &json_roots {
        extract_widget_meta_recursive(root, &mut out, 0);
        if out.table.is_none() && out.widget_type.as_deref() == Some("query_table") {
            out.table = parse_table_from_json(root);
        }
        if out.series.is_empty() && out.widget_type.as_deref() != Some("query_table") {
            out.series = parse_series_from_json(root);
        }
    }

    // 2b. Parse `query_table` from `<DATA>` YAML block if not already parsed from structured JSON.
    if out.table.is_none()
        && (out.widget_type.as_deref() == Some("query_table")
            || data_text.contains("\ncolumns:\n")
            || data_text.contains("<DATA>\ncolumns:"))
    {
        let mut tbl = parse_table_from_yaml_data(data_text);
        if let Some(ref mut t) = tbl {
            for root in &json_roots {
                apply_table_conditional_formats(root, t);
            }
        }
        out.table = tbl;
        if out.table.is_some() && out.widget_type.is_none() {
            out.widget_type = Some("query_table".into());
        }
    }

    // 3. Fallback: de-quantize Datadog's `<DATA>` quantized sparkline blocks when structured data is absent.
    if out.series.is_empty() && out.table.is_none() {
        out.series = parse_datadog_quantized_text(data_text, out.from_sec, out.to_sec);
    }
    if out.series.is_empty() && out.table.is_none() {
        out.series = parse_metric_series(rpc);
    }

    if out.image_data_url.is_some()
        || out.image_url.is_some()
        || !out.series.is_empty()
        || out.table.is_some()
        || out.title.is_some()
    {
        Some(out)
    } else {
        None
    }
}

fn extract_widget_meta_recursive(v: &Value, out: &mut WidgetToolResult, depth: usize) {
    if depth > 5 {
        return;
    }
    let Some(obj) = v.as_object() else { return };

    // Time range (`from_ts` / `to_ts` in seconds or ms)
    if out.from_sec == 0
        && let Some(ts) = obj.get("from_ts").and_then(|x| x.as_i64())
    {
        out.from_sec = if ts > 100_000_000_000 { ts / 1000 } else { ts };
    }
    if out.to_sec == 0
        && let Some(ts) = obj.get("to_ts").and_then(|x| x.as_i64())
    {
        out.to_sec = if ts > 100_000_000_000 { ts / 1000 } else { ts };
    }

    // Direct `widget_definition` (Datadog's exact get_widget structuredContent schema!)
    if let Some(def) = obj.get("widget_definition").and_then(|x| x.as_object()) {
        if out.title.is_none()
            && let Some(t) = def
                .get("title")
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            out.title = Some(t.to_owned());
            out.has_explicit_title = true;
        }
        if out.widget_type.is_none()
            && let Some(wt) = def
                .get("type")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
        {
            out.widget_type = Some(wt.to_ascii_lowercase());
        }
        if let Some(reqs) = def.get("requests").and_then(|x| x.as_array()) {
            for req in reqs {
                if out.display_type.is_none()
                    && let Some(dt) = req["display_type"].as_str().filter(|s| !s.is_empty())
                {
                    out.display_type = Some(dt.to_ascii_lowercase());
                }
                if out.palette.is_none()
                    && let Some(p) = req["style"]["palette"].as_str().filter(|s| !s.is_empty())
                {
                    out.palette = Some(p.to_ascii_lowercase());
                }
                if let Some(qs) = req["queries"].as_array() {
                    for q0 in qs {
                        if let Some(q) = q0["query"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            && !out.queries.iter().any(|x| x == q)
                        {
                            out.queries.push(q.to_owned());
                        }
                    }
                }
                if let Some(q) = req["q"].as_str().map(str::trim).filter(|s| !s.is_empty())
                    && !out.queries.iter().any(|x| x == q)
                {
                    out.queries.push(q.to_owned());
                }
                if let Some(fs) = req["formulas"].as_array() {
                    for f in fs {
                        if let Some(alias) =
                            f["alias"].as_str().map(str::trim).filter(|s| !s.is_empty())
                            && !out.formula_aliases.iter().any(|x| x == alias)
                        {
                            out.formula_aliases.push(alias.to_owned());
                        }
                    }
                }
            }
        }
        if out.markers.is_empty()
            && let Some(ms) = def.get("markers").and_then(|x| x.as_array())
        {
            for m in ms {
                if let Some(val_str) = m["value"].as_str()
                    && let Some(val) = parse_marker_value(val_str)
                {
                    let dt = m["display_type"].as_str().unwrap_or("");
                    let color = if dt.contains("error") {
                        "#dc2626"
                    } else if dt.contains("warning") {
                        "#d97706"
                    } else if dt.contains("ok") {
                        "#16a34a"
                    } else {
                        "#632ca6"
                    };
                    out.markers.push(ChartMarker {
                        value: val,
                        label: m["label"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned),
                        color: color.into(),
                    });
                }
            }
        }
    }

    if out.title.is_none()
        && let Some(t) = obj
            .get("title")
            .or_else(|| obj.get("widget_title"))
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        out.title = Some(t.to_owned());
        out.has_explicit_title = true;
    }
    if out.widget_type.is_none()
        && let Some(wt) = obj
            .get("widget_type")
            .or_else(|| obj.get("viz_type"))
            .or_else(|| obj.get("type"))
            .and_then(|x| x.as_str())
            .filter(|s| {
                matches!(
                    *s,
                    "timeseries"
                        | "query_value"
                        | "query_table"
                        | "toplist"
                        | "change"
                        | "distribution"
                        | "bars"
                )
            })
    {
        out.widget_type = Some(wt.to_owned());
    }
    if out.display_type.is_none()
        && let Some(dt) = obj
            .get("display_type")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
    {
        out.display_type = Some(dt.to_ascii_lowercase());
    }
    if out.palette.is_none()
        && let Some(p) = obj
            .get("palette")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
    {
        out.palette = Some(p.to_ascii_lowercase());
    }
    if out.image_url.is_none()
        && let Some(u) = obj
            .get("snapshot_url")
            .or_else(|| obj.get("snapshotUrl"))
            .or_else(|| obj.get("image_url"))
            .or_else(|| obj.get("imageUrl"))
            .and_then(|x| x.as_str())
            .filter(|s| s.starts_with("https://"))
    {
        out.image_url = Some(u.to_owned());
    }
    for key in ["widget", "definition", "data", "result", "config", "style"] {
        if let Some(child) = obj.get(key) {
            extract_widget_meta_recursive(child, out, depth + 1);
        }
    }
}

/// Parses a `query_table` scalar response from Datadog's `structuredContent.widget_response.data[0].attributes.columns`
/// and applies `widget_definition.requests[0].formulas[].conditional_formats[]`.
pub fn parse_table_from_json(root: &Value) -> Option<TableData> {
    let attrs = root
        .get("widget_response")
        .and_then(|wr| wr.get("data"))
        .and_then(|d| {
            d.as_array()
                .and_then(|a| a.first())
                .and_then(|x| x.get("attributes"))
                .or_else(|| d.get("attributes"))
        })
        .or_else(|| root.get("data").and_then(|d| d.get("attributes")))?;
    let cols_json = attrs["columns"].as_array()?;
    if cols_json.is_empty() {
        return None;
    }

    let formulas = root
        .get("widget_definition")
        .and_then(|d| d["requests"].as_array())
        .and_then(|r| r.first())
        .and_then(|r0| r0["formulas"].as_array());

    let mut columns = Vec::new();
    let mut col_vals: Vec<Vec<String>> = Vec::new();
    let mut num_col_idx = 0usize;

    for col in cols_json {
        let kind = col["kind"].as_str().unwrap_or("");
        let ctype = col["type"].as_str().unwrap_or("");
        let first_val_is_num = col["values"]
            .as_array()
            .and_then(|arr| arr.iter().find(|v| !v.is_null()))
            .is_some_and(|v| v.as_f64().is_some());
        let is_numeric = kind == "scalar" || ctype == "number" || first_val_is_num;
        let formula_obj = if is_numeric {
            let f = formulas.and_then(|arr| arr.get(num_col_idx));
            num_col_idx += 1;
            f
        } else {
            None
        };
        let name = formula_obj
            .and_then(|f| f["alias"].as_str())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                col["meta"]["name"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| {
                col["meta"]["header"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| col["id"].as_str().filter(|s| !s.trim().is_empty()))
            .or_else(|| col["name"].as_str().filter(|s| !s.trim().is_empty()))
            .unwrap_or("Column")
            .to_owned();
        let formats = formula_obj
            .map(extract_conditional_formats)
            .unwrap_or_default();

        let vals: Vec<String> = col["values"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|item| {
                        if let Some(n) = item.as_f64() {
                            format_table_number(n)
                        } else if let Some(s) = item.as_str() {
                            s.to_owned()
                        } else if let Some(a) = item.as_array() {
                            a.iter()
                                .filter_map(|x| x.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        } else {
                            "—".into()
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        columns.push(TableColumn {
            name,
            is_numeric,
            formats,
        });
        col_vals.push(vals);
    }

    let row_count = col_vals.iter().map(Vec::len).max().unwrap_or(0);
    if row_count == 0 {
        return None;
    }
    let mut rows = Vec::with_capacity(row_count);
    for r in 0..row_count {
        let row: Vec<String> = col_vals
            .iter()
            .map(|cv| cv.get(r).cloned().unwrap_or_else(|| "—".into()))
            .collect();
        rows.push(row);
    }
    Some(TableData { columns, rows })
}

/// Parses Datadog's `<DATA>` YAML `columns:` + `rows:` table block emitted by `get_widget` for `query_table`.
pub fn parse_table_from_yaml_data(text: &str) -> Option<TableData> {
    let data_block = if let Some((_, after)) = text.split_once("<DATA>") {
        after.split("</DATA>").next().unwrap_or(after)
    } else {
        text
    };
    let mut col_names: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut section = "";
    let mut cur_row: Vec<String> = Vec::new();

    for line in data_block.lines() {
        let trimmed = line.trim();
        if trimmed == "columns:" {
            section = "columns";
            continue;
        }
        if trimmed == "rows:" {
            section = "rows";
            continue;
        }
        match section {
            "columns" => {
                if let Some(item) = trimmed.strip_prefix("- ") {
                    col_names.push(item.trim().trim_matches(['"', '\'']).to_owned());
                }
            }
            "rows" => {
                if let Some(first_cell) = trimmed.strip_prefix("- - ") {
                    if !cur_row.is_empty() {
                        rows.push(std::mem::take(&mut cur_row));
                    }
                    cur_row.push(first_cell.trim().trim_matches(['"', '\'']).to_owned());
                } else if let Some(cell) = trimmed.strip_prefix("- ") {
                    cur_row.push(cell.trim().trim_matches(['"', '\'']).to_owned());
                }
            }
            _ => {}
        }
    }
    if !cur_row.is_empty() {
        rows.push(cur_row);
    }
    if col_names.is_empty() || rows.is_empty() {
        return None;
    }
    let columns: Vec<TableColumn> = col_names
        .into_iter()
        .enumerate()
        .map(|(ci, name)| {
            let is_numeric = rows
                .iter()
                .take(5)
                .filter_map(|r| r.get(ci))
                .any(|v| v.parse::<f64>().is_ok());
            TableColumn {
                name,
                is_numeric,
                formats: Vec::new(),
            }
        })
        .collect();
    Some(TableData { columns, rows })
}

fn extract_conditional_formats(formula: &Value) -> Vec<ConditionalFormat> {
    let Some(arr) = formula["conditional_formats"].as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|cf| {
            let comparator = cf["comparator"].as_str()?.to_owned();
            let value = cf["value"].as_f64()?;
            let palette = cf["palette"].as_str()?.to_owned();
            Some(ConditionalFormat {
                comparator,
                value,
                palette,
            })
        })
        .collect()
}

fn apply_table_conditional_formats(root: &Value, table: &mut TableData) {
    let Some(formulas) = root
        .get("widget_definition")
        .and_then(|d| d["requests"].as_array())
        .and_then(|r| r.first())
        .and_then(|r0| r0["formulas"].as_array())
    else {
        return;
    };
    let mut num_idx = 0usize;
    for col in &mut table.columns {
        if !col.is_numeric {
            continue;
        }
        let matched = formulas
            .iter()
            .find(|f| {
                f["alias"]
                    .as_str()
                    .is_some_and(|a| a.eq_ignore_ascii_case(&col.name))
            })
            .or_else(|| formulas.get(num_idx));
        if let Some(f) = matched {
            col.formats = extract_conditional_formats(f);
        }
        num_idx += 1;
    }
}

fn format_table_number(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{:.0}", v)
    } else if v.abs() >= 100.0 {
        format!("{v:.0}")
    } else if v.abs() >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

fn evaluate_conditional_format(
    val: f64,
    formats: &[ConditionalFormat],
) -> Option<(&'static str, &'static str)> {
    for cf in formats {
        let hit = match cf.comparator.as_str() {
            ">" => val > cf.value,
            ">=" => val >= cf.value,
            "<" => val < cf.value,
            "<=" => val <= cf.value,
            "==" | "=" => (val - cf.value).abs() < 1e-9,
            _ => false,
        };
        if hit {
            return Some(match cf.palette.as_str() {
                "white_on_green" => ("#34b357", "#ffffff"),
                "white_on_yellow" => ("#e8a317", "#ffffff"),
                "white_on_red" => ("#e03e3e", "#ffffff"),
                "white_on_gray" => ("#64748b", "#ffffff"),
                "green_on_white" => ("#ecfdf5", "#15803d"),
                "yellow_on_white" => ("#fefce8", "#b45309"),
                "red_on_white" => ("#fef2f2", "#b91c1c"),
                _ => ("#f1f5f9", "#0f172a"),
            });
        }
    }
    None
}

/// Renders a crisp Datadog-style `query_table` SVG thumbnail with conditional-format cell fills
/// (matching Datadog's green/yellow/red health tables) and returns a `data:image/svg+xml;base64,...` URL.
pub fn render_table_svg_data_url(
    title: &str,
    table: &TableData,
    from_sec: i64,
    to_sec: i64,
) -> String {
    let svg = render_table_svg(title, table, from_sec, to_sec);
    format!(
        "data:image/svg+xml;base64,{}",
        base64_standard_encode(svg.as_bytes())
    )
}

pub fn render_table_svg(title: &str, table: &TableData, from_sec: i64, to_sec: i64) -> String {
    let width = 560.0_f64;
    let visible_rows = table.rows.len().min(8);
    let has_more = table.rows.len() > visible_rows;
    let header_h = 34.0_f64;
    let col_hdr_h = 24.0_f64;
    let row_h = 22.0_f64;
    let footer_h = if has_more { 20.0 } else { 8.0 };
    let height = header_h + col_hdr_h + (visible_rows as f64) * row_h + footer_h;

    let mut svg = String::with_capacity(4096);
    svg.push_str(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height:.0}" width="{width}" height="{height:.0}" role="img" aria-label="{}">"#,
        xml_escape(title)
    ));
    svg.push_str(
        r#"<defs><style>text{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif;}</style></defs>"#,
    );
    svg.push_str(&format!(
        r##"<rect x="0.5" y="0.5" width="{}" height="{:.1}" rx="8" fill="#ffffff" stroke="#e2e8f0" stroke-width="1"/>"##,
        width - 1.0,
        height - 1.0
    ));

    // Title bar
    let range_pill = format_range_badge(from_sec, to_sec);
    let title_short = truncate_chars(title, 54);
    svg.push_str(r##"<circle cx="18" cy="18" r="4" fill="#632ca6"/>"##);
    svg.push_str(&format!(
        r##"<text x="28" y="22" font-size="11.5" font-weight="600" fill="#0f172a">{}</text>"##,
        xml_escape(&title_short)
    ));
    if !range_pill.is_empty() {
        let pill_w = (range_pill.len() as f64 * 6.5 + 14.0).max(36.0);
        let pill_x = width - pill_w - 10.0;
        svg.push_str(&format!(
            r##"<rect x="{pill_x:.1}" y="8" width="{pill_w:.1}" height="18" rx="9" fill="#f3e8ff" stroke="#d8b4fe" stroke-width="0.8"/>"##
        ));
        svg.push_str(&format!(
            r##"<text x="{:.1}" y="20.5" font-size="10" font-weight="600" fill="#632ca6" text-anchor="middle">{}</text>"##,
            pill_x + pill_w / 2.0,
            xml_escape(&range_pill)
        ));
    }

    let pad_x = 10.0_f64;
    let inner_w = width - pad_x * 2.0;
    let col_count = table.columns.len().clamp(1, 6);
    let col_widths: Vec<f64> = if col_count == 1 {
        vec![inner_w]
    } else {
        // Weight numeric columns proportionally to header length so wide headers like
        // `MAX POD UPTIME (MIN)` never crowd adjacent narrow columns like `JOBS` / `PODS`.
        let first_w = (inner_w * 0.28).clamp(144.0, 176.0);
        let remaining_w = inner_w - first_w;
        let weights: Vec<f64> = (1..col_count)
            .map(|ci| (table.columns[ci].name.chars().count().clamp(7, 22) as f64) + 3.0)
            .collect();
        let sum_w: f64 = weights.iter().sum::<f64>().max(1.0);
        let mut widths = Vec::with_capacity(col_count);
        widths.push(first_w);
        for w in weights {
            widths.push(remaining_w * (w / sum_w));
        }
        widths
    };
    let mut col_starts = Vec::with_capacity(col_count);
    let mut cur_x = pad_x;
    for &w in &col_widths {
        col_starts.push(cur_x);
        cur_x += w;
    }
    let col_x = |ci: usize| -> (f64, f64) { (col_starts[ci], col_widths[ci]) };

    // Column header band
    svg.push_str(&format!(
        r##"<rect x="{pad_x:.1}" y="{header_h:.1}" width="{inner_w:.1}" height="{col_hdr_h:.1}" fill="#f8fafc"/>"##
    ));
    svg.push_str(&format!(
        r##"<line x1="{pad_x:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="#e2e8f0" stroke-width="1"/>"##,
        header_h + col_hdr_h,
        pad_x + inner_w,
        header_h + col_hdr_h
    ));
    for (ci, col) in table.columns.iter().enumerate().take(col_count) {
        let (x, w) = col_x(ci);
        let hdr = truncate_chars(&col.name.to_uppercase(), if ci == 0 { 22 } else { 20 });
        let (tx, anchor) = if col.is_numeric && ci > 0 {
            (x + w - 8.0, "end")
        } else {
            (x + 8.0, "start")
        };
        svg.push_str(&format!(
            r##"<text x="{tx:.1}" y="{:.1}" font-size="8.2" font-weight="700" fill="#475569" text-anchor="{anchor}">{}</text>"##,
            header_h + 15.5,
            xml_escape(&hdr)
        ));
    }

    // Data rows with Datadog conditional-format colored cells
    for (ri, row) in table.rows.iter().take(visible_rows).enumerate() {
        let ry = header_h + col_hdr_h + (ri as f64) * row_h;
        for (ci, col) in table.columns.iter().enumerate().take(col_count) {
            let (x, w) = col_x(ci);
            let raw = row.get(ci).map(String::as_str).unwrap_or("—");
            let parsed_num = raw.parse::<f64>().ok();
            let display = match parsed_num {
                Some(n) if col.is_numeric => format_table_number(n),
                _ => truncate_chars(raw, if ci == 0 { 25 } else { 16 }),
            };
            let cond = parsed_num.and_then(|n| evaluate_conditional_format(n, &col.formats));
            let (bg, fg, weight) = match cond {
                Some((b, f)) => (Some(b), f, "600"),
                None => (
                    if ri % 2 == 1 { Some("#f8fafc") } else { None },
                    "#1e293b",
                    "500",
                ),
            };
            if let Some(bg_hex) = bg {
                let inset = if cond.is_some() { 0.8 } else { 0.0 };
                let rx_attr = if cond.is_some() { r#" rx="1.5""# } else { "" };
                svg.push_str(&format!(
                    r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}"{rx_attr} fill="{bg_hex}"/>"#,
                    x + inset,
                    ry + 0.8,
                    (w - inset * 2.0).max(1.0),
                    row_h - 1.6
                ));
            }
            let (tx, anchor) = if col.is_numeric && ci > 0 {
                (x + w - 8.0, "end")
            } else {
                (x + 8.0, "start")
            };
            svg.push_str(&format!(
                r#"<text x="{tx:.1}" y="{:.1}" font-size="10" font-weight="{weight}" fill="{fg}" text-anchor="{anchor}">{}</text>"#,
                ry + 14.5,
                xml_escape(&display)
            ));
        }
        svg.push_str(&format!(
            r##"<line x1="{pad_x:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="#e2e8f0" stroke-width="0.7"/>"##,
            ry + row_h,
            pad_x + inner_w,
            ry + row_h
        ));
    }

    if has_more {
        let more = format!("+{} more rows", table.rows.len() - visible_rows);
        svg.push_str(&format!(
            r##"<text x="{:.1}" y="{:.1}" font-size="9.5" fill="#64748b" text-anchor="end">{more}</text>"##,
            pad_x + inner_w - 6.0,
            height - 6.0
        ));
    }

    svg.push_str("</svg>");
    svg
}

/// Converts a raw Datadog metric query like
/// `sum:kubernetes_state.pod.count{kube_node:aks-system-*,kube_cluster_name:falcon-phx-ca} by {kube_node}`
/// into a clean fallback card title like `kubernetes_state.pod.count (aks-system-*, falcon-phx-ca)`.
pub fn prettify_datadog_query_title(query: &str) -> Option<String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let before_brace = trimmed.split('{').next().unwrap_or(trimmed);
    let metric = before_brace
        .rsplit(':')
        .next()
        .unwrap_or(before_brace)
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '_' && c != '-');
    if metric.is_empty() {
        return None;
    }
    if let Some((_, after)) = trimmed.split_once('{')
        && let Some((scope, _)) = after.split_once('}')
    {
        let tags: Vec<&str> = scope
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != "*")
            .filter_map(|t| t.split_once(':').map(|(_, v)| v).or(Some(t)))
            .take(2)
            .collect();
        if !tags.is_empty() {
            return Some(format!("{metric} ({})", tags.join(", ")));
        }
    }
    Some(metric.to_owned())
}

/// De-quantizes Datadog `get_widget` `<DATA>` text blocks (`quantized[0=min, 99=max]: 7,8,...`)
/// as a clean fallback if `structuredContent.widget_response` is absent.
fn parse_datadog_quantized_text(text: &str, from_sec: i64, to_sec: i64) -> Vec<ChartSeries> {
    let mut out = Vec::new();
    let mut last_label: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("quantized[")
            && let Some((bounds, vals_str)) = rest.split_once("]:")
        {
            let mut min_v: Option<f64> = None;
            let mut max_v: Option<f64> = None;
            for part in bounds.split(',') {
                let p = part.trim();
                if let Some(v) = p.strip_prefix("0=") {
                    min_v = v.trim().parse::<f64>().ok();
                } else if let Some(v) = p.strip_prefix("99=") {
                    max_v = v.trim().parse::<f64>().ok();
                }
            }
            if let (Some(lo), Some(hi)) = (min_v, max_v) {
                let raw_vals: Vec<&str> = vals_str.split(',').map(str::trim).collect();
                let n = raw_vals.len().max(1);
                let mut points = Vec::new();
                for (i, tok) in raw_vals.iter().enumerate() {
                    if let Ok(q) = tok.parse::<f64>()
                        && q.is_finite()
                    {
                        let val = lo + (q / 99.0) * (hi - lo);
                        let t = if from_sec > 0 && to_sec > from_sec && n > 1 {
                            from_sec as f64
                                + (i as f64 / (n - 1) as f64) * (to_sec - from_sec) as f64
                        } else {
                            i as f64
                        };
                        points.push((t, val));
                    }
                }
                if !points.is_empty() {
                    out.push(ChartSeries {
                        label: last_label
                            .take()
                            .unwrap_or_else(|| format!("Series {}", out.len() + 1)),
                        points,
                    });
                }
            }
        } else if !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && !trimmed.starts_with('<')
            && trimmed.contains("avg=")
            && let Some(tok) = trimmed.split_whitespace().next()
        {
            last_label = Some(tok.to_owned());
        }
    }
    out
}

/// Parses timeseries data from a Datadog MCP `get_datadog_metric` JSON-RPC result
/// (supports Datadog v1 `series[].pointlist`, v2 `data.attributes.{times,values}`,
/// top-level JSON arrays `[{ scope, points/pointlist/timestamps+values }]`, and embedded JSON in prose).
pub fn parse_metric_series(rpc: &Value) -> Vec<ChartSeries> {
    let result = match rpc.get("result") {
        Some(r) if r["isError"].as_bool() != Some(true) => r,
        _ => return Vec::new(),
    };
    if let Some(sc) = result.get("structuredContent")
        && !sc.is_null()
    {
        let series = parse_series_from_json(sc);
        if !series.is_empty() {
            return series;
        }
    }
    if let Some(arr) = result["content"].as_array() {
        let mut combined = String::new();
        for item in arr {
            if let Some(t) = item["text"].as_str() {
                if !combined.is_empty() {
                    combined.push('\n');
                }
                combined.push_str(t);
            }
        }
        let trimmed = combined.trim();
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            let series = parse_series_from_json(&v);
            if !series.is_empty() {
                return series;
            }
        }
        // Try top-level JSON array embedded in prose (e.g. Datadog MCP `... [{ "scope": ..., ... }]`).
        if let Some(start) = trimmed.find("[{")
            && let Some(end) = trimmed.rfind(']')
            && end > start
            && let Ok(v) = serde_json::from_str::<Value>(&trimmed[start..=end])
        {
            let series = parse_series_from_json(&v);
            if !series.is_empty() {
                return series;
            }
        }
        // Try JSON object embedded in prose or code fence.
        if let Some(start) = trimmed.find('{')
            && let Some(end) = trimmed.rfind('}')
            && end > start
            && let Ok(v) = serde_json::from_str::<Value>(&trimmed[start..=end])
        {
            let series = parse_series_from_json(&v);
            if !series.is_empty() {
                return series;
            }
        }
        return parse_series_from_text(trimmed);
    }
    Vec::new()
}

pub fn parse_series_from_json(v: &Value) -> Vec<ChartSeries> {
    parse_series_from_json_depth(v, 0)
}

fn parse_series_from_json_depth(v: &Value, depth: usize) -> Vec<ChartSeries> {
    if depth > 5 {
        return Vec::new();
    }
    let mut out = Vec::new();

    // Format 0: Top-level JSON array `[{ scope, metric, points/pointlist/bins/timestamps+values }]`
    if let Some(arr) = v.as_array() {
        for item in arr {
            if let Some(s) = parse_single_series_obj(item) {
                out.push(s);
            }
        }
        if !out.is_empty() {
            return out;
        }
        for item in arr.iter().take(6) {
            let nested = parse_series_from_json_depth(item, depth + 1);
            if !nested.is_empty() {
                out.extend(nested);
            }
        }
        if !out.is_empty() {
            return out;
        }
    }

    // Format 1: Datadog v1 / wrapped `series` / `timeseries` / `data` / `datasets` array of series objects.
    let series_arr = v["series"]
        .as_array()
        .or_else(|| v["timeseries"].as_array())
        .or_else(|| v["datasets"].as_array())
        .or_else(|| v["metrics"].as_array())
        .or_else(|| v["data"]["series"].as_array())
        .or_else(|| v["result"]["series"].as_array())
        .or_else(|| v["results"].as_array())
        .or_else(|| v["data"].as_array());
    if let Some(arr) = series_arr {
        for s in arr {
            if let Some(parsed) = parse_single_series_obj(s) {
                out.push(parsed);
            }
        }
        if !out.is_empty() {
            return out;
        }
    }

    // Format 2: Datadog v2 `data.attributes.{times, values, series}` OR `data[0].attributes.{times | from_date+interval, values, series}`
    // (Datadog's `get_widget` returns `widget_response.data` as a 1-element array!).
    let attrs = v
        .get("data")
        .and_then(|d| {
            d.get("attributes").or_else(|| {
                d.as_array()
                    .and_then(|a| a.first())
                    .and_then(|x| x.get("attributes"))
            })
        })
        .or_else(|| v.get("attributes"))
        .unwrap_or(v);
    let times_opt = attrs["times"]
        .as_array()
        .or_else(|| attrs["timestamps"].as_array());
    if let Some(values) = attrs["values"].as_array() {
        let start_sec_fallback = attrs["intervals"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|x| x["start_time"].as_f64())
            .or_else(|| attrs["from_date"].as_f64())
            .map(normalize_ts_sec_f64);
        let step_sec_fallback = attrs["intervals"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|x| x["milliseconds"].as_f64())
            .or_else(|| attrs["interval"].as_f64())
            .map(|ms| if ms > 1000.0 { ms / 1000.0 } else { ms });

        if times_opt.is_some() || (start_sec_fallback.is_some() && step_sec_fallback.is_some()) {
            let meta_series = attrs["series"].as_array();
            for (s_idx, row) in values.iter().enumerate() {
                let Some(vals) = row.as_array() else { continue };
                let label = meta_series
                    .and_then(|ms| ms.get(s_idx))
                    .map(series_label_from_obj)
                    .unwrap_or_else(|| format!("Series {}", s_idx + 1));
                let mut points = Vec::new();
                for (i, v_item) in vals.iter().enumerate() {
                    let t_opt = if let Some(times) = times_opt {
                        times.get(i).and_then(parse_timestamp_value)
                    } else if let (Some(s0), Some(step)) = (start_sec_fallback, step_sec_fallback) {
                        Some(s0 + (i as f64) * step)
                    } else {
                        None
                    };
                    if let (Some(t), Some(val)) = (t_opt, v_item.as_f64())
                        && val.is_finite()
                    {
                        points.push((t, val));
                    }
                }
                if !points.is_empty() {
                    out.push(ChartSeries { label, points });
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
    }

    // Format 2b: Datadog v2 scalar response `data[0].attributes.columns` (query_value / toplist)
    if let Some(cols) = attrs["columns"].as_array() {
        let mut group_labels: Option<Vec<String>> = None;
        let mut num_vals: Option<(String, Vec<f64>)> = None;
        for col in cols {
            let ctype = col["type"].as_str().unwrap_or("");
            if ctype == "group"
                && let Some(vals) = col["values"].as_array()
            {
                let labels: Vec<String> = vals
                    .iter()
                    .map(|item| {
                        item.as_array()
                            .and_then(|a| a.first())
                            .and_then(|x| x.as_str())
                            .or_else(|| item.as_str())
                            .unwrap_or("Group")
                            .to_owned()
                    })
                    .collect();
                group_labels = Some(labels);
            } else if ctype == "number"
                && let Some(vals) = col["values"].as_array()
            {
                let name = col["name"].as_str().unwrap_or("Value").to_owned();
                let nums: Vec<f64> = vals.iter().filter_map(|x| x.as_f64()).collect();
                if !nums.is_empty() {
                    num_vals = Some((name, nums));
                }
            }
        }
        if let Some((col_name, nums)) = num_vals {
            if let Some(labels) = group_labels {
                for (i, val) in nums.into_iter().enumerate() {
                    let lbl = labels
                        .get(i)
                        .cloned()
                        .unwrap_or_else(|| format!("Item {}", i + 1));
                    out.push(ChartSeries {
                        label: lbl,
                        points: vec![(i as f64, val)],
                    });
                }
            } else if let Some(&first) = nums.first() {
                out.push(ChartSeries {
                    label: col_name,
                    points: vec![(0.0, first)],
                });
            }
            if !out.is_empty() {
                return out;
            }
        }
    }

    // Format 3: Single series object directly at top level.
    if let Some(s) = parse_single_series_obj(v) {
        out.push(s);
        return out;
    }

    // Format 4: Recursively unwrap common nested envelopes (`widget_response`, `widget`, `response`, `payload`, etc.).
    if let Some(obj) = v.as_object() {
        for key in [
            "widget_response",
            "data",
            "result",
            "results",
            "response",
            "responses",
            "widget",
            "widgets",
            "payload",
            "chart",
            "graph",
            "queries",
            "query_results",
            "metric_results",
        ] {
            if let Some(child) = obj.get(key) {
                let nested = parse_series_from_json_depth(child, depth + 1);
                if !nested.is_empty() {
                    out.extend(nested);
                    return out;
                }
            }
        }
    }

    out
}

fn parse_single_series_obj(s: &Value) -> Option<ChartSeries> {
    let label = series_label_from_obj(s);

    // Parallel arrays: `{ timestamps / times: [...], values: [...] }`
    let ts_arr = s["timestamps"].as_array().or_else(|| s["times"].as_array());
    if let (Some(ts), Some(vals)) = (ts_arr, s["values"].as_array()) {
        let mut points = Vec::new();
        for (i, v_item) in vals.iter().enumerate() {
            if let (Some(t), Some(val)) =
                (ts.get(i).and_then(parse_timestamp_value), v_item.as_f64())
                && val.is_finite()
            {
                points.push((t, val));
            }
        }
        if !points.is_empty() {
            return Some(ChartSeries { label, points });
        }
    }

    // Nested points or binned buckets array:
    // `pointlist` / `points` / `data_points` / `datapoints` / `bins` / `buckets` / `windows` / `intervals` / `data` / `values`
    let pts_raw = s["pointlist"]
        .as_array()
        .or_else(|| s["points"].as_array())
        .or_else(|| s["data_points"].as_array())
        .or_else(|| s["datapoints"].as_array())
        .or_else(|| s["bins"].as_array())
        .or_else(|| s["binned_data"].as_array())
        .or_else(|| s["buckets"].as_array())
        .or_else(|| s["windows"].as_array())
        .or_else(|| s["intervals"].as_array())
        .or_else(|| s["timeseries"].as_array())
        .or_else(|| s["data"].as_array())
        .or_else(|| s["values"].as_array())?;

    let mut points = Vec::new();
    for (idx, p) in pts_raw.iter().enumerate() {
        if let Some(pair) = p.as_array()
            && pair.len() >= 2
            && let (Some(t), Some(val)) = (parse_timestamp_value(&pair[0]), pair[1].as_f64())
            && val.is_finite()
        {
            points.push((t, val));
        } else if let Some(obj) = p.as_object()
            && let Some(val) = obj
                .get("value")
                .or_else(|| obj.get("val"))
                .or_else(|| obj.get("y"))
                .or_else(|| obj.get("avg"))
                .or_else(|| obj.get("mean"))
                .or_else(|| obj.get("max"))
                .or_else(|| obj.get("sum"))
                .or_else(|| obj.get("last"))
                .and_then(|x| x.as_f64())
            && val.is_finite()
        {
            let t = obj
                .get("timestamp")
                .or_else(|| obj.get("ts"))
                .or_else(|| obj.get("time"))
                .or_else(|| obj.get("start"))
                .or_else(|| obj.get("start_time"))
                .or_else(|| obj.get("from"))
                .or_else(|| obj.get("x"))
                .and_then(parse_timestamp_value)
                .unwrap_or(idx as f64);
            points.push((t, val));
        } else if let Some(val) = p.as_f64()
            && val.is_finite()
        {
            points.push((idx as f64, val));
        }
    }
    if points.is_empty() {
        None
    } else {
        Some(ChartSeries { label, points })
    }
}

fn parse_timestamp_value(v: &Value) -> Option<f64> {
    if let Some(n) = v.as_f64() {
        return Some(normalize_ts_sec_f64(n));
    }
    let s = v.as_str()?.trim();
    if let Ok(n) = s.parse::<f64>() {
        return Some(normalize_ts_sec_f64(n));
    }
    parse_iso8601_utc(s).map(|sec| sec as f64)
}

/// Parses `YYYY-MM-DDTHH:MM:SS...` into epoch seconds (UTC).
fn parse_iso8601_utc(s: &str) -> Option<i64> {
    if s.len() < 19 || &s[4..5] != "-" || &s[7..8] != "-" {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    let hh: i64 = s[11..13].parse().ok()?;
    let mm: i64 = s[14..16].parse().ok()?;
    let ss: i64 = s[17..19].parse().ok()?;
    // Inverse Howard Hinnant days-from-civil.
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = y_adj.div_euclid(400);
    let yoe = y_adj - era * 400;
    let m_adj = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * m_adj + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

fn series_label_from_obj(s: &Value) -> String {
    if let Some(tags) = s["group_tags"]
        .as_array()
        .or_else(|| s["tag_set"].as_array())
    {
        let joined: Vec<&str> = tags.iter().filter_map(|t| t.as_str()).take(2).collect();
        if !joined.is_empty() {
            return joined.join(", ");
        }
    }
    if let Some(scope) = s["scope"].as_str().filter(|x| !x.is_empty() && *x != "*") {
        return scope.to_owned();
    }
    s["display_name"]
        .as_str()
        .or_else(|| s["metric"].as_str())
        .or_else(|| s["name"].as_str())
        .or_else(|| s["expression"].as_str())
        .unwrap_or("Metric")
        .to_owned()
}

fn normalize_ts_sec_f64(t: f64) -> f64 {
    if t > 100_000_000_000.0 { t / 1000.0 } else { t }
}

/// Strict fallback text parser for genuine timestamped tabular timeseries (`<iso-or-epoch> | <val>`).
/// Never scrapes arbitrary non-timestamped numbers from prose or quantized summaries.
fn parse_series_from_text(text: &str) -> Vec<ChartSeries> {
    let mut points = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim().trim_matches('|').trim();
        let parts: Vec<&str> = trimmed
            .split(['|', '\t', ','])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() >= 2
            && let Some(ts) = parse_str_timestamp(parts[0])
            && let Ok(val) = parts[parts.len() - 1].replace(',', "").parse::<f64>()
            && val.is_finite()
        {
            points.push((ts, val));
        }
    }
    if points.len() >= 2 {
        vec![ChartSeries {
            label: "Series".into(),
            points,
        }]
    } else {
        Vec::new()
    }
}

fn parse_str_timestamp(s: &str) -> Option<f64> {
    if let Ok(n) = s.parse::<f64>()
        && n > 1_000_000_000.0
    {
        return Some(normalize_ts_sec_f64(n));
    }
    parse_iso8601_utc(s).map(|sec| sec as f64)
}

/// Renders a crisp Datadog-style SVG graph thumbnail and returns a `data:image/svg+xml;base64,...` URL
/// suitable for `<img src="...">` inside sandboxed webviews with strict CSP.
pub fn render_widget_svg_data_url(spec: &WidgetSpec, series: &[ChartSeries]) -> String {
    let svg = render_widget_svg(spec, series);
    format!(
        "data:image/svg+xml;base64,{}",
        base64_standard_encode(svg.as_bytes())
    )
}

/// Renders the raw SVG markup for a Datadog widget (timeseries/area/bars/query_value/toplist).
pub fn render_widget_svg(spec: &WidgetSpec, series: &[ChartSeries]) -> String {
    let width = 560.0_f64;
    let height = 216.0_f64;
    let palette = choose_palette(spec.palette.as_deref());

    let mut svg = String::with_capacity(4096);
    svg.push_str(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}" role="img" aria-label="{}">"#,
        xml_escape(&spec.title)
    ));
    svg.push_str(
        r#"<defs><style>text{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif;}</style></defs>"#,
    );
    // Clean Datadog widget surface
    svg.push_str(&format!(
        r##"<rect x="0.5" y="0.5" width="{}" height="{}" rx="8" fill="#ffffff" stroke="#e2e8f0" stroke-width="1"/>"##,
        width - 1.0,
        height - 1.0
    ));

    // Top title strip
    let range_pill = format_range_badge(spec.from_sec, spec.to_sec);
    let title_short = truncate_chars(&spec.title, 54);
    svg.push_str(r##"<circle cx="18" cy="20" r="4" fill="#632ca6"/>"##);
    svg.push_str(&format!(
        r##"<text x="28" y="24" font-size="12" font-weight="600" fill="#0f172a">{}</text>"##,
        xml_escape(&title_short)
    ));
    if !range_pill.is_empty() {
        let pill_w = (range_pill.len() as f64 * 6.5 + 14.0).max(40.0);
        let pill_x = width - pill_w - 12.0;
        svg.push_str(&format!(
            r##"<rect x="{pill_x:.1}" y="10" width="{pill_w:.1}" height="18" rx="9" fill="#f3e8ff" stroke="#d8b4fe" stroke-width="0.8"/>"##
        ));
        svg.push_str(&format!(
            r##"<text x="{:.1}" y="22.5" font-size="10" font-weight="600" fill="#632ca6" text-anchor="middle">{}</text>"##,
            pill_x + pill_w / 2.0,
            xml_escape(&range_pill)
        ));
    }

    // Dispatch by widget type / data availability
    let non_empty: Vec<&ChartSeries> = series.iter().filter(|s| !s.points.is_empty()).collect();
    if non_empty.is_empty() {
        render_empty_widget_body(&mut svg, spec, width, height);
        svg.push_str("</svg>");
        return svg;
    }

    if spec.widget_type == "query_value" {
        render_query_value_body(&mut svg, spec, &non_empty, palette[0], width, height);
        svg.push_str("</svg>");
        return svg;
    }

    if spec.widget_type == "toplist" {
        render_toplist_body(&mut svg, &non_empty, &palette, width, height);
        svg.push_str("</svg>");
        return svg;
    }

    // Timeseries / Area / Bars plot (supports up to 10 series, matching Datadog's Top-10 charts!)
    let plot_x = 46.0_f64;
    let plot_y = 38.0_f64;
    let plot_w = width - plot_x - 14.0;
    let plot_h = 132.0_f64;
    let max_series = 10usize;

    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for s in non_empty.iter().take(max_series) {
        for &(x, y) in &s.points {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }
    for m in &spec.markers {
        min_y = min_y.min(m.value);
        max_y = max_y.max(m.value);
    }
    // Anchor Y axis to 0 when all points are non-negative (Datadog default) and compute clean tick bounds.
    if min_y > 0.0 {
        min_y = 0.0;
    }
    let (axis_min_y, axis_max_y, y_ticks) = nice_y_axis(min_y, max_y);
    if (max_x - min_x).abs() < 1e-9 {
        max_x = min_x + 1.0;
    }

    let map_x = |x: f64| plot_x + ((x - min_x) / (max_x - min_x)) * plot_w;
    let map_y = |y: f64| plot_y + plot_h - ((y - axis_min_y) / (axis_max_y - axis_min_y)) * plot_h;
    let base_y = map_y(axis_min_y.max(0.0).min(axis_max_y));

    // Horizontal gridlines & clean Y-axis labels (e.g. 0, 100, 200, 300, 400)
    for (i, &val) in y_ticks.iter().enumerate() {
        let y = map_y(val);
        let stroke = if i == 0 { "#cbd5e1" } else { "#f1f5f9" };
        svg.push_str(&format!(
            r##"<line x1="{plot_x:.1}" y1="{y:.1}" x2="{:.1}" y2="{y:.1}" stroke="{stroke}" stroke-width="1"/>"##,
            plot_x + plot_w
        ));
        svg.push_str(&format!(
            r##"<text x="{:.1}" y="{:.1}" font-size="9.5" fill="#64748b" text-anchor="end">{}</text>"##,
            plot_x - 6.0,
            y + 3.0,
            xml_escape(&format_compact_number(val))
        ));
    }

    let is_bars = spec.display_type == "bars" || spec.display_type == "bar";
    let is_area = spec.display_type == "area";

    for (idx, s) in non_empty.iter().take(max_series).enumerate() {
        let color = palette[idx % palette.len()];
        let sampled = downsample_points(&s.points, 140);
        if is_bars {
            let bar_w = (plot_w / (sampled.len().max(1) as f64) * 0.72).clamp(2.0, 14.0);
            for &(x, y) in &sampled {
                let px = map_x(x) - bar_w / 2.0;
                let py = map_y(y);
                let bh = (base_y - py).abs().max(1.0);
                svg.push_str(&format!(
                    r#"<rect x="{px:.1}" y="{:.1}" width="{bar_w:.1}" height="{bh:.1}" fill="{color}" fill-opacity="0.85" rx="1"/>"#,
                    py.min(base_y)
                ));
            }
        } else {
            let mut poly = String::new();
            for (pi, &(x, y)) in sampled.iter().enumerate() {
                if pi > 0 {
                    poly.push(' ');
                }
                poly.push_str(&format!("{:.1},{:.1}", map_x(x), map_y(y)));
            }
            if is_area && sampled.len() >= 2 {
                let first_x = map_x(sampled[0].0);
                let last_x = map_x(sampled[sampled.len() - 1].0);
                let opacity = if non_empty.len() == 1 { "0.86" } else { "0.24" };
                svg.push_str(&format!(
                    r#"<polygon points="{first_x:.1},{base_y:.1} {poly} {last_x:.1},{base_y:.1}" fill="{color}" fill-opacity="{opacity}"/>"#
                ));
            }
            let sw = if non_empty.len() > 4 { "1.35" } else { "1.8" };
            svg.push_str(&format!(
                r#"<polyline points="{poly}" fill="none" stroke="{color}" stroke-width="{sw}" stroke-linejoin="round" stroke-linecap="round"/>"#
            ));
        }
    }

    // Threshold markers with Datadog-style colored labels (e.g. "Allocatable pod cap (250)")
    for m in spec.markers.iter().take(3) {
        let my = map_y(m.value);
        if my >= plot_y && my <= plot_y + plot_h {
            svg.push_str(&format!(
                r#"<line x1="{plot_x:.1}" y1="{my:.1}" x2="{:.1}" y2="{my:.1}" stroke="{}" stroke-width="1.15" stroke-dasharray="4 3" stroke-opacity="0.85"/>"#,
                plot_x + plot_w,
                m.color
            ));
            if let Some(ref lbl) = m.label {
                svg.push_str(&format!(
                    r#"<text x="{:.1}" y="{:.1}" font-size="8.8" font-weight="600" fill="{}" fill-opacity="0.92">{}</text>"#,
                    plot_x + 4.0,
                    (my - 3.0).max(plot_y + 9.0),
                    m.color,
                    xml_escape(&truncate_chars(lbl, 36))
                ));
            }
        }
    }

    // X-axis time ticks (5 evenly spaced ticks across the window)
    let x_y = plot_y + plot_h + 13.0;
    if max_x > 1_000_000_000.0 {
        for ti in 0..=4 {
            let frac = ti as f64 / 4.0;
            let ts = (min_x + (max_x - min_x) * frac) as i64;
            let tx = plot_x + plot_w * frac;
            let anchor = match ti {
                0 => "start",
                4 => "end",
                _ => "middle",
            };
            let span_sec = (max_x - min_x) as i64;
            let lbl = format_axis_time(ts, span_sec);
            svg.push_str(&format!(
                r##"<text x="{tx:.1}" y="{x_y:.1}" font-size="9.5" fill="#64748b" text-anchor="{anchor}">{}</text>"##,
                xml_escape(&lbl)
            ));
        }
    }

    // Bottom legend with color swatches, compact tag names, latest values, and "+N more"
    let legend_y = height - 11.0;
    let mut lx = plot_x;
    let mut shown = 0usize;
    for (idx, s) in non_empty.iter().take(4).enumerate() {
        let color = palette[idx % palette.len()];
        let latest = s.points.last().map(|p| p.1).unwrap_or(0.0);
        let short_name = compact_series_label(&s.label);
        let item_txt = format!(
            "{} ({})",
            middle_truncate(&short_name, 18),
            format_compact_number(latest)
        );
        let est_w = (item_txt.len() as f64) * 5.4 + 22.0;
        if lx + est_w > width - 64.0 && idx > 0 {
            break;
        }
        svg.push_str(&format!(
            r#"<rect x="{lx:.1}" y="{:.1}" width="8" height="8" rx="2" fill="{color}"/>"#,
            legend_y - 7.5
        ));
        svg.push_str(&format!(
            r##"<text x="{:.1}" y="{legend_y:.1}" font-size="9.5" fill="#334155">{}</text>"##,
            lx + 11.0,
            xml_escape(&item_txt)
        ));
        lx += est_w;
        shown += 1;
    }
    if non_empty.len() > shown {
        let more = format!("+{} more", non_empty.len() - shown);
        svg.push_str(&format!(
            r##"<text x="{:.1}" y="{legend_y:.1}" font-size="9.5" fill="#64748b" text-anchor="end">{more}</text>"##,
            width - 14.0
        ));
    }

    svg.push_str("</svg>");
    svg
}

fn render_query_value_body(
    svg: &mut String,
    spec: &WidgetSpec,
    series: &[&ChartSeries],
    color: &str,
    width: f64,
    height: f64,
) {
    let latest = series[0].points.last().map(|p| p.1).unwrap_or(0.0);
    let val_str = format_compact_number(latest);
    let unit = spec.unit_hint.as_deref().unwrap_or("");
    let display = if unit.is_empty() {
        val_str
    } else {
        format!("{val_str} {unit}")
    };
    svg.push_str(&format!(
        r#"<text x="28" y="114" font-size="42" font-weight="700" fill="{color}">{}</text>"#,
        xml_escape(&display)
    ));
    svg.push_str(&format!(
        r##"<text x="28" y="142" font-size="11" fill="#64748b">{}</text>"##,
        xml_escape(&truncate_chars(&series[0].label, 68))
    ));
    // Subtle mini sparkline on the right half
    if series[0].points.len() >= 2 {
        let sampled = downsample_points(&series[0].points, 60);
        let sx = width * 0.56;
        let sw = width - sx - 20.0;
        let sy = 56.0;
        let sh = height - 96.0;
        let min_y = sampled.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let max_y = sampled
            .iter()
            .map(|p| p.1)
            .fold(f64::NEG_INFINITY, f64::max);
        let span_y = (max_y - min_y).max(1.0);
        let mut poly = String::new();
        for (i, &(_, y)) in sampled.iter().enumerate() {
            let px = sx + (i as f64 / (sampled.len() - 1).max(1) as f64) * sw;
            let py = sy + sh - ((y - min_y) / span_y) * sh;
            if i > 0 {
                poly.push(' ');
            }
            poly.push_str(&format!("{px:.1},{py:.1}"));
        }
        svg.push_str(&format!(
            r#"<polyline points="{poly}" fill="none" stroke="{color}" stroke-width="2" stroke-opacity="0.7"/>"#
        ));
    }
}

fn render_toplist_body(
    svg: &mut String,
    series: &[&ChartSeries],
    palette: &[&str],
    width: f64,
    _height: f64,
) {
    let mut ranked: Vec<(&str, f64)> = series
        .iter()
        .filter_map(|s| s.points.last().map(|p| (s.label.as_str(), p.1)))
        .collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let max_val = ranked.first().map(|x| x.1.abs()).unwrap_or(1.0).max(1e-9);
    let bar_x = 18.0;
    let bar_max_w = width - 92.0;
    for (idx, (lbl, val)) in ranked.iter().take(5).enumerate() {
        let y = 46.0 + idx as f64 * 31.0;
        let bw = ((val.abs() / max_val) * bar_max_w).max(4.0);
        let color = palette[idx % palette.len()];
        svg.push_str(&format!(
            r##"<text x="{bar_x:.1}" y="{:.1}" font-size="10.5" fill="#334155">{}</text>"##,
            y,
            xml_escape(&truncate_chars(lbl, 56))
        ));
        svg.push_str(&format!(
            r#"<rect x="{bar_x:.1}" y="{:.1}" width="{bw:.1}" height="10" rx="3" fill="{color}" fill-opacity="0.85"/>"#,
            y + 5.0
        ));
        svg.push_str(&format!(
            r##"<text x="{:.1}" y="{:.1}" font-size="10.5" font-weight="600" fill="#0f172a" text-anchor="end">{}</text>"##,
            width - 16.0,
            y + 13.5,
            xml_escape(&format_compact_number(*val))
        ));
    }
}

fn render_empty_widget_body(svg: &mut String, spec: &WidgetSpec, width: f64, height: f64) {
    svg.push_str(&format!(
        r##"<rect x="16" y="42" width="{}" height="{}" rx="6" fill="#f8fafc" stroke="#e2e8f0" stroke-dasharray="4 3"/>"##,
        width - 32.0,
        height - 60.0
    ));
    let query_preview = spec
        .queries
        .first()
        .map(|q| truncate_chars(q, 66))
        .unwrap_or_else(|| format!("Widget type: {}", spec.widget_type));
    svg.push_str(&format!(
        r##"<text x="{:.1}" y="106" font-size="12" font-weight="600" fill="#475569" text-anchor="middle">Datadog {} widget</text>"##,
        width / 2.0,
        xml_escape(&spec.widget_type)
    ));
    svg.push_str(&format!(
        r##"<text x="{:.1}" y="128" font-size="10.5" fill="#64748b" text-anchor="middle">{}</text>"##,
        width / 2.0,
        xml_escape(&query_preview)
    ));
}

/// Computes compact summary field chips for a live chart (Latest, Min/Max, Series count, Window).
pub fn summarize_chart_fields(spec: &WidgetSpec, series: &[ChartSeries]) -> Vec<String> {
    let mut fields = Vec::new();
    let non_empty: Vec<&ChartSeries> = series.iter().filter(|s| !s.points.is_empty()).collect();
    if let Some(first) = non_empty.first() {
        if let Some(&(_, latest)) = first.points.last() {
            fields.push(format!("Latest {}", format_compact_number(latest)));
        }
        let max_v = non_empty
            .iter()
            .flat_map(|s| s.points.iter().map(|p| p.1))
            .fold(f64::NEG_INFINITY, f64::max);
        if max_v.is_finite() {
            fields.push(format!("Max {}", format_compact_number(max_v)));
        }
    }
    if non_empty.len() > 1 {
        fields.push(format!("{} series", non_empty.len()));
    }
    let rng = format_range_badge(spec.from_sec, spec.to_sec);
    if !rng.is_empty() {
        fields.push(rng);
    }
    fields
}

/// Applies extracted widget metadata + rendered SVG chart data URL onto a dashboard/monitor `LinkPreview`.
pub fn attach_widget_preview(
    card: &mut LinkPreview,
    spec: &WidgetSpec,
    series: &[ChartSeries],
    cache_key: &str,
) {
    let data_url = render_widget_svg_data_url(spec, series);
    let chart_fields = summarize_chart_fields(spec, series);
    if !chart_fields.is_empty() {
        card.fields = chart_fields;
    }
    card.image_url = Some(format!("datadog-chart://{cache_key}"));
    card.image_data_url = Some(data_url);
}

fn nice_y_axis(min_y: f64, max_y: f64) -> (f64, f64, Vec<f64>) {
    let lo = min_y.min(0.0);
    let raw_span = (max_y - lo).max(1e-6);
    let raw_step = raw_span / 4.0;
    let mag = 10.0_f64.powf(raw_step.log10().floor());
    let norm = raw_step / mag;
    let step = if norm <= 1.0 {
        mag
    } else if norm <= 2.0 {
        2.0 * mag
    } else if norm <= 2.5 {
        2.5 * mag
    } else if norm <= 5.0 {
        5.0 * mag
    } else {
        10.0 * mag
    };
    let axis_min = (lo / step).floor() * step;
    let mut axis_max = ((max_y / step).ceil() * step).max(axis_min + step);
    if axis_max < max_y {
        axis_max += step;
    }
    let mut ticks = Vec::new();
    let mut cur = axis_min;
    for _ in 0..8 {
        ticks.push(cur);
        if cur >= axis_max - step * 1e-6 {
            break;
        }
        cur += step;
    }
    (axis_min, axis_max, ticks)
}

fn compact_series_label(raw: &str) -> String {
    if let Some((_, val)) = raw.split_once(':')
        && !val.is_empty()
    {
        return val.to_owned();
    }
    raw.to_owned()
}

fn choose_palette(name: Option<&str>) -> [&'static str; 10] {
    match name {
        Some("warm" | "red") => [
            "#c8102e", "#e11d48", "#f97316", "#eab308", "#be123c", "#fb7185", "#ea580c", "#d97706",
            "#9f1239", "#f43f5e",
        ],
        Some("cool" | "blue") => [
            "#2563eb", "#0ea5e9", "#06b6d4", "#6366f1", "#14b8a6", "#3b82f6", "#0284c7", "#4f46e5",
            "#0891b2", "#60a5fa",
        ],
        Some("green") => [
            "#16a34a", "#10b981", "#22c55e", "#14b8a6", "#84cc16", "#059669", "#15803d", "#0d9488",
            "#4ade80", "#65a30d",
        ],
        Some("purple") => [
            "#632ca6", "#7c3aed", "#a855f7", "#c084fc", "#4f46e5", "#9333ea", "#6d28d9", "#8b5cf6",
            "#5b21b6", "#a78bfa",
        ],
        // Datadog `dog_classic` 10-color palette (blues, purples, golds, teals)
        _ => [
            "#2563eb", "#632ca6", "#eab308", "#38bdf8", "#8b5cf6", "#f59e0b", "#14b8a6", "#4f46e5",
            "#0ea5e9", "#ec4899",
        ],
    }
}

fn downsample_points(pts: &[(f64, f64)], max_pts: usize) -> Vec<(f64, f64)> {
    if pts.len() <= max_pts {
        return pts.to_vec();
    }
    let step = (pts.len() - 1) as f64 / (max_pts - 1) as f64;
    (0..max_pts)
        .map(|i| pts[((i as f64) * step).round().min((pts.len() - 1) as f64) as usize])
        .collect()
}

fn format_compact_number(v: f64) -> String {
    let abs = v.abs();
    if abs >= 1_000_000_000.0 {
        format!("{:.1}B", v / 1_000_000_000.0)
    } else if abs >= 1_000_000.0 {
        format!("{:.1}M", v / 1_000_000.0)
    } else if abs >= 1_000.0 {
        format!("{:.1}K", v / 1_000.0)
    } else if (v - v.round()).abs() < 1e-6 {
        format!("{:.0}", v)
    } else if abs >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

fn format_range_badge(from_sec: i64, to_sec: i64) -> String {
    if from_sec <= 0 || to_sec <= from_sec {
        return String::new();
    }
    let secs = to_sec - from_sec;
    if secs >= 86_400 {
        let days = (secs as f64 / 86_400.0).round() as i64;
        format!("{days}d")
    } else if secs >= 3600 {
        let hrs = (secs as f64 / 3600.0).round() as i64;
        format!("{hrs}h")
    } else {
        let mins = (secs / 60).max(1);
        format!("{mins}m")
    }
}

/// Pure-Rust epoch-seconds to ISO-8601 UTC string (`YYYY-MM-DDTHH:MM:SSZ`), Howard Hinnant algorithm.
pub fn format_iso8601_utc(epoch_sec: i64) -> String {
    let (y, m, d, hh, mm, ss) = split_utc(epoch_sec);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

fn format_axis_time(epoch_sec: i64, span_sec: i64) -> String {
    let (_, m, d, hh, mm, _) = split_utc(epoch_sec);
    let mon = match m {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        _ => "Dec",
    };
    if span_sec >= 2 * 86_400 {
        format!("{mon} {d}")
    } else {
        format!("{hh:02}:{mm:02}")
    }
}

fn split_utc(epoch_sec: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = epoch_sec.div_euclid(86_400);
    let sod = epoch_sec.rem_euclid(86_400);
    let hh = (sod / 3600) as u32;
    let mm = ((sod % 3600) / 60) as u32;
    let ss = (sod % 60) as u32;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    if m <= 2 {
        y += 1;
    }
    (y, m, d, hh, mm, ss)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// Preserves both prefix and distinguishing suffix (e.g. `aks-sys…vmss000056`).
fn middle_truncate(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars || max_chars < 6 {
        return s.to_owned();
    }
    let tail_len = (max_chars - 1) * 3 / 5;
    let head_len = max_chars - 1 - tail_len;
    let head: String = chars[..head_len].iter().collect();
    let tail: String = chars[chars.len() - tail_len..].iter().collect();
    format!("{head}…{tail}")
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn extract_query_param(url: &str, key: &str) -> Option<String> {
    let query = url.split_once('?')?.1.split('#').next()?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_focused_widget_resolves_template_vars_and_renders_svg() {
        let dash = serde_json::json!({
            "title": "Local-Path PV Cleanup — Health",
            "template_variables": [
                { "name": "cluster", "prefix": "kube_cluster_name", "default": "*" }
            ],
            "widgets": [
                {
                    "id": 111,
                    "definition": { "type": "note", "content": "Overview" }
                },
                {
                    "id": 4501250880499831_u64,
                    "definition": {
                        "type": "timeseries",
                        "title": "Active pv-cleanup Jobs",
                        "requests": [{
                            "display_type": "area",
                            "style": { "palette": "warm" },
                            "queries": [{
                                "data_source": "metrics",
                                "query": "sum:kubernetes_state.job.active{$cluster,kube_cronjob:*pv-cleanup*} by {kube_cluster_name}"
                            }]
                        }],
                        "markers": [{ "value": "y = 50", "display_type": "error dashed" }]
                    }
                }
            ]
        });
        let url = "https://msi.datadoghq.com/dashboard/vdq-ztf-xnj?tile_focus=4501250880499831&from_ts=1794378947325&to_ts=1796970947325&tpl_var_cluster=falcon-phx-ca";
        let spec = extract_dashboard_widget(url, &dash).expect("should find focused widget");
        assert_eq!(spec.title, "Active pv-cleanup Jobs");
        assert_eq!(spec.display_type, "area");
        assert_eq!(spec.palette.as_deref(), Some("warm"));
        assert_eq!(
            spec.queries,
            vec![
                "sum:kubernetes_state.job.active{kube_cluster_name:falcon-phx-ca,kube_cronjob:*pv-cleanup*} by {kube_cluster_name}"
            ]
        );
        assert_eq!(spec.from_sec, 1_794_378_947);
        assert_eq!(spec.to_sec, 1_796_970_947);
        assert_eq!(spec.markers.len(), 1);

        let rpc = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "result": {
                "content": [{
                    "type": "text",
                    "text": serde_json::json!({
                        "series": [{
                            "metric": "kubernetes_state.job.active",
                            "scope": "kube_cluster_name:falcon-phx-ca",
                            "pointlist": [
                                [1794378947000.0, 12.0],
                                [1795674947000.0, 48.0],
                                [1796970947000.0, 62.0]
                            ]
                        }]
                    }).to_string()
                }]
            }
        });
        let series = parse_metric_series(&rpc);
        assert_eq!(series.len(), 1);
        assert_eq!(series[0].points.len(), 3);

        let svg = render_widget_svg(&spec, &series);
        assert!(svg.contains("<svg "));
        assert!(svg.contains("Active pv-cleanup Jobs"));
        assert!(svg.contains("#c8102e")); // warm red palette!
        assert!(svg.contains("30d"));
        assert!(svg.contains("<polygon "));
        assert!(svg.contains("stroke-dasharray=\"4 3\""));
    }

    #[test]
    fn builds_metric_tool_args_from_live_mcp_schema() {
        let schema_int = serde_json::json!({
            "properties": {
                "query": { "type": "string" },
                "from": { "type": "integer", "description": "Start timestamp in seconds" },
                "to": { "type": "integer", "description": "End timestamp in seconds" }
            }
        });
        let args = build_metric_tool_args(Some(&schema_int), "avg:cpu{*}", 1700000000, 1700003600);
        assert_eq!(args["query"], "avg:cpu{*}");
        assert_eq!(args["from"], 1700000000);
        assert_eq!(args["to"], 1700003600);

        let schema_iso = serde_json::json!({
            "properties": {
                "metric_query": { "type": "string" },
                "start_time": { "type": "string" },
                "end_time": { "type": "string" }
            }
        });
        let args2 = build_metric_tool_args(Some(&schema_iso), "avg:cpu{*}", 1700000000, 1700003600);
        assert_eq!(args2["metric_query"], "avg:cpu{*}");
        assert_eq!(args2["start_time"], "2023-11-14T22:13:20Z");
        assert_eq!(args2["end_time"], "2023-11-14T23:13:20Z");

        let schema_dd_mcp = serde_json::json!({
            "properties": {
                "context": { "type": "string" },
                "response_format": { "type": "string", "enum": ["timeseries", "scalar"] },
                "queries": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string" },
                            "query": { "type": "string" },
                            "data_source": { "type": "string" }
                        }
                    }
                },
                "from": { "anyOf": [{ "type": "string" }, { "type": "integer" }] },
                "to": { "anyOf": [{ "type": "string" }, { "type": "integer" }] }
            }
        });
        let args3 =
            build_metric_tool_args(Some(&schema_dd_mcp), "avg:cpu{*}", 1700000000, 1700003600);
        assert_eq!(args3["response_format"], "timeseries");
        assert_eq!(args3["queries"][0]["query"], "avg:cpu{*}");
        assert_eq!(args3["queries"][0]["name"], "q0");
        assert_eq!(args3["from"], "2023-11-14T22:13:20Z");
        assert!(args3["context"].as_str().is_some_and(|s| !s.is_empty()));

        // Verify top-level JSON array embedded in prose + ISO-8601 timestamps parses cleanly.
        let rpc_arr = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 9,
            "result": {
                "content": [{
                    "type": "text",
                    "text": "Metric query results:\n[{\"scope\":\"cluster:falcon\",\"timestamps\":[\"2026-12-01T00:00:00Z\",\"2026-12-10T00:00:00Z\"],\"values\":[1200.0,2100.0]}]"
                }]
            }
        });
        let parsed = parse_metric_series(&rpc_arr);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].label, "cluster:falcon");
        assert_eq!(parsed[0].points.len(), 2);
        assert_eq!(parsed[0].points[1].1, 2100.0);
    }

    #[test]
    fn parses_real_datadog_get_widget_structured_content_with_markers_and_line_series() {
        let rpc = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "result": {
                "content": [{
                    "type": "text",
                    "text": "Rendered timeseries\n  quantized[0=84, 99=349.7]: 7,8,9,0\n  quantized[0=54, 99=344.8]: 26,10"
                }],
                "structuredContent": {
                    "from_ts": 1794378947,
                    "to_ts": 1796970947,
                    "render_summary": {
                        "text": "Rendered timeseries with 2 series over 3 points (last 30d)."
                    },
                    "widget_definition": {
                        "title": "",
                        "type": "timeseries",
                        "markers": [
                            { "display_type": "error dashed", "label": "Allocatable pod cap (250)", "value": "y = 250" },
                            { "display_type": "warning dashed", "label": "80% saturation (200)", "value": "y = 200" }
                        ],
                        "requests": [{
                            "display_type": "line",
                            "style": { "palette": "dog_classic" },
                            "queries": [{
                                "data_source": "metrics",
                                "query": "sum:kubernetes_state.pod.count{kube_node:aks-system-*,kube_cluster_name:falcon-phx-ca} by {kube_node}"
                            }]
                        }]
                    },
                    "widget_response": {
                        "data": [{
                            "attributes": {
                                "times": [1794378947000_i64, 1795674947000_i64, 1796970947000_i64],
                                "values": [
                                    [140.0, 349.7, 84.0],
                                    [120.0, 344.8, 91.0]
                                ],
                                "series": [
                                    { "group_tags": ["kube_node:aks-system-42717909-vmss000056"] },
                                    { "group_tags": ["kube_node:aks-system-42717909-vmss000004"] }
                                ]
                            }
                        }]
                    }
                }
            }
        });
        let res = parse_widget_tool_result(&rpc).expect("should parse structuredContent");
        assert!(!res.has_explicit_title);
        assert!(res.title.is_none());
        assert!(res.description.is_none());
        assert_eq!(res.queries.len(), 1);
        assert_eq!(
            prettify_datadog_query_title(&res.queries[0]).as_deref(),
            Some("kubernetes_state.pod.count (aks-system-*, falcon-phx-ca)")
        );
        assert_eq!(res.display_type.as_deref(), Some("line"));
        assert_eq!(res.palette.as_deref(), Some("dog_classic"));
        assert_eq!(res.markers.len(), 2);
        assert_eq!(res.from_sec, 1794378947);
        assert_eq!(res.to_sec, 1796970947);
        assert_eq!(res.series.len(), 2);
        assert_eq!(res.series[0].points[1].1, 349.7);
        assert_eq!(res.series[1].points[2].1, 91.0);

        let spec = WidgetSpec {
            id: None,
            title: "System Node Pod-Slot Recovery (Top 10 aks-system-* Nodes)".into(),
            widget_type: "timeseries".into(),
            display_type: res.display_type.unwrap(),
            palette: res.palette,
            data_source: "metrics".into(),
            queries: Vec::new(),
            markers: res.markers,
            from_sec: res.from_sec,
            to_sec: res.to_sec,
            unit_hint: None,
        };
        let svg = render_widget_svg(&spec, &res.series);
        assert!(
            !svg.contains("<polygon "),
            "line display_type must not draw area polygon"
        );
        assert!(svg.contains("Allocatable pod cap (250)"));
        assert!(svg.contains("80% saturation (200)"));
        assert!(svg.contains("400")); // clean rounded Y-axis top tick!
        assert!(svg.contains("vmss000056")); // middle-truncated legend preserves distinguishing node suffix!
    }

    #[test]
    fn parses_datadog_query_table_with_conditional_formats_and_renders_svg() {
        let yaml_text = "Rendered query_table widget.\n\n<DATA>\ncolumns:\n    - kube_cluster_name\n    - Since Success (min)\n    - Jobs\n    - Pods\n    - Max Pod Uptime (min)\nrows:\n    - - stage-eastus-nebius-1\n      - 5.567\n      - 3\n      - 1\n      - 15.17\n    - - falcon-phx-ca\n      - 5.267\n      - 36\n      - 34\n      - 4146\n</DATA>";
        let rpc = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "result": {
                "content": [{ "type": "text", "text": yaml_text }],
                "structuredContent": {
                    "content_text": yaml_text,
                    "from_ts": 1796967347,
                    "to_ts": 1796970947,
                    "widget_definition": {
                        "title": "",
                        "type": "query_table",
                        "requests": [{
                            "formulas": [
                                {
                                    "alias": "Since Success (min)",
                                    "conditional_formats": [
                                        { "comparator": ">", "palette": "white_on_red", "value": 90 },
                                        { "comparator": "<=", "palette": "white_on_green", "value": 45 }
                                    ]
                                },
                                {
                                    "alias": "Jobs",
                                    "conditional_formats": [
                                        { "comparator": ">", "palette": "white_on_red", "value": 10 },
                                        { "comparator": "<=", "palette": "white_on_green", "value": 5 }
                                    ]
                                },
                                {
                                    "alias": "Pods",
                                    "conditional_formats": [
                                        { "comparator": ">", "palette": "white_on_red", "value": 10 },
                                        { "comparator": "<=", "palette": "white_on_green", "value": 5 }
                                    ]
                                },
                                {
                                    "alias": "Max Pod Uptime (min)",
                                    "conditional_formats": [
                                        { "comparator": ">", "palette": "white_on_red", "value": 30 },
                                        { "comparator": "<=", "palette": "white_on_green", "value": 30 }
                                    ]
                                }
                            ],
                            "queries": [
                                { "query": "max:kubernetes_state.cronjob.duration_since_last_successful{kube_namespace:local-path-storage,kube_cronjob:pv-cleanup} by {kube_cluster_name}" }
                            ]
                        }]
                    }
                }
            }
        });

        let res = parse_widget_tool_result(&rpc).expect("should parse query_table");
        assert_eq!(res.widget_type.as_deref(), Some("query_table"));
        assert!(res.description.is_none());
        let tbl = res.table.expect("table data");
        assert_eq!(tbl.columns.len(), 5);
        assert_eq!(tbl.rows.len(), 2);
        assert_eq!(tbl.rows[0][0], "stage-eastus-nebius-1");
        assert_eq!(tbl.rows[1][0], "falcon-phx-ca");

        let svg = render_table_svg(
            "Fleet pv-cleanup Health Summary (Last 1h)",
            &tbl,
            res.from_sec,
            res.to_sec,
        );
        assert!(svg.contains("Fleet pv-cleanup Health Summary (Last 1h)"));
        assert!(svg.contains("KUBE_CLUSTER_NAME"));
        assert!(svg.contains("stage-eastus-nebius-1"));
        assert!(svg.contains("#34b357")); // green healthy cells
        assert!(svg.contains("#e03e3e")); // red unhealthy cells on falcon-phx-ca (36 jobs, 34 pods, 4146m uptime)
        assert!(svg.contains("1h"));

        // Also verify Datadog's real JSON:API `widget_response.data[0].attributes.columns` (`kind: "scalar"`, `meta.name`)!
        let json_rpc = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 4,
            "result": {
                "structuredContent": {
                    "from_ts": 1796967347,
                    "to_ts": 1796970947,
                    "widget_definition": {
                        "title": "",
                        "type": "query_table",
                        "requests": [{
                            "formulas": [
                                {
                                    "alias": "Since Success (min)",
                                    "conditional_formats": [
                                        { "comparator": ">", "palette": "white_on_red", "value": 90 },
                                        { "comparator": "<=", "palette": "white_on_green", "value": 45 }
                                    ]
                                },
                                {
                                    "alias": "Jobs",
                                    "conditional_formats": [
                                        { "comparator": ">", "palette": "white_on_red", "value": 10 },
                                        { "comparator": "<=", "palette": "white_on_green", "value": 5 }
                                    ]
                                }
                            ]
                        }]
                    },
                    "widget_response": {
                        "data": [{
                            "attributes": {
                                "columns": [
                                    {
                                        "id": "kube_cluster_name",
                                        "kind": "string_list",
                                        "meta": { "name": "kube_cluster_name" },
                                        "values": [["stage-eastus-nebius-1"], ["falcon-phx-ca"]]
                                    },
                                    {
                                        "id": "since_success / 60",
                                        "kind": "scalar",
                                        "meta": { "name": "since_success / 60" },
                                        "values": [5.566666, 5.266666]
                                    },
                                    {
                                        "id": "default_zero(jobs)",
                                        "kind": "scalar",
                                        "meta": { "name": "default_zero(jobs)" },
                                        "values": [3.0, 36.0]
                                    }
                                ]
                            }
                        }]
                    }
                }
            }
        });
        let res2 = parse_widget_tool_result(&json_rpc).expect("should parse JSON:API table");
        let tbl2 = res2.table.expect("table data");
        assert_eq!(tbl2.columns[0].name, "kube_cluster_name");
        assert_eq!(tbl2.columns[1].name, "Since Success (min)");
        assert_eq!(tbl2.columns[2].name, "Jobs");
        assert!(tbl2.columns[1].is_numeric);
        assert_eq!(tbl2.columns[2].formats.len(), 2);
        let svg2 = render_table_svg(
            "Fleet pv-cleanup Health Summary (Last 1h)",
            &tbl2,
            1796967347,
            1796970947,
        );
        assert!(svg2.contains("KUBE_CLUSTER_NAME"));
        assert!(svg2.contains("SINCE SUCCESS (MIN)"));
        assert!(svg2.contains("JOBS"));
        assert!(svg2.contains("#34b357"));
        assert!(svg2.contains("#e03e3e"));
        assert!(svg2.contains(r#"rx="1.5""#));
    }
}
