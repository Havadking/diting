//! 热门股票词典、A 股代码识别、增量词典与 Markdown 行情链接转换（1:1 移植自 `utils/stock.ts`）。

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::OnceLock;

use diting_core::models::MessageEntry;
use gpui_kit::{FontWeight, HighlightStyle, Hsla};
use regex::Regex;

const POPULAR_STOCKS: &[(&str, &str)] = &[
    // 光模块 / CPO / AI 硬件
    ("中际旭创", "300308"),
    ("新易盛", "300502"),
    ("天孚通信", "300394"),
    ("工业富联", "601138"),
    ("中科曙光", "603019"),
    ("浪潮信息", "000977"),
    ("软通动力", "301236"),
    ("胜宏科技", "300476"),
    // 芯片 / 半导体 / 算力
    ("寒武纪", "688256"),
    ("海光信息", "688041"),
    ("中芯国际", "688981"),
    ("北方华创", "002371"),
    ("兆易创新", "603986"),
    ("韦尔股份", "603501"),
    ("澜起科技", "688008"),
    // 新能源 / 电池 / 汽车
    ("宁德时代", "300750"),
    ("比亚迪", "002594"),
    ("赛力斯", "601127"),
    ("长安汽车", "000625"),
    ("江淮汽车", "600418"),
    ("长城汽车", "601633"),
    ("亿纬锂能", "300014"),
    // 白酒 / 消费
    ("贵州茅台", "600519"),
    ("五粮液", "000858"),
    ("泸州老窖", "000568"),
    ("山西汾酒", "600809"),
    // 券商 / 金融
    ("东方财富", "300059"),
    ("同花顺", "300033"),
    ("指南针", "300803"),
    ("中信证券", "600030"),
    ("中国平安", "601318"),
    ("招商银行", "600036"),
    // 消费电子 / PCB / 材料
    ("立讯精密", "002475"),
    ("歌尔股份", "002241"),
    ("沪电股份", "002463"),
    ("生益科技", "600183"),
    ("铜冠铜箔", "301217"),
    ("德福科技", "301511"),
    ("致尚科技", "301486"),
    ("金牛化工", "600722"),
    ("莲花控股", "600186"),
    ("诺德股份", "600110"),
    ("桂林旅游", "000978"),
    // 资源 / 红利
    ("紫金矿业", "601899"),
    ("洛阳钼业", "603993"),
    ("长江电力", "600900"),
    ("中国神华", "601088"),
    ("中国移动", "600941"),
    ("中国海油", "600938"),
    ("药明康德", "603259"),
    // 核心指数
    ("上证指数", "000001"),
    ("沪深300", "000300"),
    ("创业板指", "399006"),
    ("科创50", "000688"),
];

pub fn get_market(code: &str) -> &'static str {
    if code.len() != 6 {
        return "sh";
    }
    if code.starts_with("600")
        || code.starts_with("601")
        || code.starts_with("603")
        || code.starts_with("605")
        || code.starts_with("688")
        || code.starts_with("689")
        || code.starts_with("900")
        || code.starts_with("51")
        || code.starts_with("56")
        || code.starts_with("58")
    {
        return "sh";
    }
    if code.starts_with("000")
        || code.starts_with("001")
        || code.starts_with("002")
        || code.starts_with("003")
        || code.starts_with("300")
        || code.starts_with("301")
        || code.starts_with("200")
        || code.starts_with("15")
        || code.starts_with("16")
    {
        return "sz";
    }
    if code.starts_with("920")
        || code.starts_with("83")
        || code.starts_with("87")
        || code.starts_with("88")
        || code.starts_with("43")
    {
        return "bj";
    }
    "sh"
}

pub fn get_stock_quote_url(code: &str, market: Option<&str>) -> String {
    let m = market.unwrap_or_else(|| get_market(code)).to_lowercase();
    if m == "bj" {
        format!("https://quote.eastmoney.com/concept/bj{code}.html")
    } else {
        format!("https://quote.eastmoney.com/{m}{code}.html")
    }
}

fn news_code_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)news,(\d{6})").expect("news code regex"))
}

fn content_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:\$([^\$\r\n()]+?)\((?:[A-Za-z]{2})?(\d{6})\)\$|([\p{Han}A-Za-z0-9]{2,8})[（(](?:[A-Za-z]{2})?(\d{6})[）)])")
            .expect("content tag regex")
    })
}

fn code_match_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(\$[^\$\r\n()]+?\((?:[A-Za-z]{2})?\d{6}\)\$)|([\p{Han}A-Za-z0-9]{2,8}[（(](?:[A-Za-z]{2})?\d{6}[）)])|(\$[^\$\r\n]{2,12}\$)|(\b(?:SH|SZ|BJ)\d{6}\b)|(\b\d{6}\.(?:SH|SZ|BJ)\b)|(\b(?:60[0135]\d{3}|68[89]\d{3}|00[0123]\d{3}|30[01]\d{3}|920\d{3})\b)",
        )
        .expect("stock code regex")
    })
}

/// 增量股票词典：仅扫描新到达条目，避免长列表重复全扫。
pub struct IncrementalStockDict {
    seen_keys: HashSet<String>,
    dict: HashMap<String, String>,
    name_regex: Option<Regex>,
}

impl Default for IncrementalStockDict {
    fn default() -> Self {
        Self::new()
    }
}

impl IncrementalStockDict {
    pub fn new() -> Self {
        let mut dict = HashMap::new();
        for &(name, code) in POPULAR_STOCKS {
            dict.insert(name.to_string(), code.to_string());
        }
        let name_regex = build_name_regex(&dict);
        Self {
            seen_keys: HashSet::new(),
            dict,
            name_regex,
        }
    }

    pub fn ingest(&mut self, items: &[MessageEntry]) {
        let mut dirty = false;
        for it in items {
            if it.key.is_empty() || !self.seen_keys.insert(it.key.clone()) {
                continue;
            }
            if !it.bar.is_empty() && it.bar != "—" {
                if let Some(cap) = news_code_re().captures(&it.link) {
                    if let Some(code) = cap.get(1) {
                        let clean_bar = it.bar.trim().trim_end_matches('吧');
                        if clean_bar.chars().count() >= 2 && !self.dict.contains_key(clean_bar) {
                            self.dict
                                .insert(clean_bar.to_string(), code.as_str().to_string());
                            dirty = true;
                        }
                    }
                }
            }
            for cap in content_tag_re().captures_iter(&it.content) {
                let pair = match (cap.get(1), cap.get(2)) {
                    (Some(n), Some(c)) => Some((n.as_str().trim(), c.as_str().trim())),
                    _ => match (cap.get(3), cap.get(4)) {
                        (Some(n), Some(c)) => Some((n.as_str().trim(), c.as_str().trim())),
                        _ => None,
                    },
                };
                if let Some((name, code)) = pair {
                    if name.chars().count() >= 2 && !self.dict.contains_key(name) {
                        self.dict.insert(name.to_string(), code.to_string());
                        dirty = true;
                    }
                }
            }
        }
        if dirty {
            self.name_regex = build_name_regex(&self.dict);
        }
    }

    /// 查找文本中的所有股票命中区间，返回 `(byte_start, byte_end, quote_url)`。
    pub fn find_stock_ranges(&self, text: &str) -> Vec<(usize, usize, String)> {
        let mut ranges: Vec<(usize, usize, String)> = Vec::new();

        for m in code_match_re().find_iter(text) {
            if let Some(url) = self.resolve_match_url(m.as_str()) {
                ranges.push((m.start(), m.end(), url));
            }
        }

        if let Some(re) = &self.name_regex {
            for m in re.find_iter(text) {
                if ranges
                    .iter()
                    .any(|(s, e, _)| m.start() < *e && m.end() > *s)
                {
                    continue;
                }
                if let Some(code) = self.dict.get(m.as_str()) {
                    ranges.push((m.start(), m.end(), get_stock_quote_url(code, None)));
                }
            }
        }

        ranges.sort_by_key(|(s, _, _)| *s);
        ranges
    }

    fn resolve_match_url(&self, raw: &str) -> Option<String> {
        let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() == 6 {
            let upper = raw.to_uppercase();
            let market = if upper.contains("SH") {
                Some("sh")
            } else if upper.contains("SZ") {
                Some("sz")
            } else if upper.contains("BJ") {
                Some("bj")
            } else {
                None
            };
            return Some(get_stock_quote_url(&digits, market));
        }
        let inner = raw.trim_matches('$').trim();
        self.dict
            .get(inner)
            .map(|code| get_stock_quote_url(code, None))
    }

    /// 将纯文本转为带个股行情链接与搜索词高亮的 Markdown（供支持划词复制的 `TextView` 渲染）。
    pub fn to_rich_markdown(&self, text: &str, keyword: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let stock_ranges = self.find_stock_ranges(text);
        if stock_ranges.is_empty() && keyword.trim().is_empty() {
            return escape_markdown_plain(text);
        }

        let mut out = String::with_capacity(text.len() + 64);
        let mut cursor = 0usize;
        for (start, end, url) in stock_ranges {
            if start > cursor {
                out.push_str(&format_plain_with_keyword(&text[cursor..start], keyword));
            }
            let label = escape_markdown_plain(&text[start..end]);
            out.push('[');
            out.push_str(&label);
            out.push_str("](");
            out.push_str(&url);
            out.push(')');
            cursor = end;
        }
        if cursor < text.len() {
            out.push_str(&format_plain_with_keyword(&text[cursor..], keyword));
        }
        out
    }

    /// 将文本压为单行并精简 `$股票名(代码)$` 外壳，返回 `(展示纯文本, 高亮区间)`，
    /// 供紧凑扫盘流通过 `StyledText` 单行零开销渲染并保留股市红与搜索关键词高亮。
    pub fn to_inline_styled_runs(
        &self,
        text: &str,
        keyword: &str,
        stock_color: Hsla,
        kw_bg: Hsla,
    ) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
        let single_line = collapse_whitespace_single_line(text);
        if single_line.is_empty() {
            return (String::new(), Vec::new());
        }

        let stock_ranges = self.find_stock_ranges(&single_line);
        let stock_style = HighlightStyle {
            color: Some(stock_color),
            font_weight: Some(FontWeight::MEDIUM),
            ..Default::default()
        };
        let kw_style = HighlightStyle {
            background_color: Some(kw_bg),
            ..Default::default()
        };

        let mut out = String::with_capacity(single_line.len());
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        let mut cursor = 0usize;

        for (start, end, _) in stock_ranges {
            if start > cursor {
                append_plain_segment_with_kw(
                    &single_line[cursor..start],
                    keyword,
                    kw_style,
                    &mut out,
                    &mut highlights,
                );
            }
            let raw = &single_line[start..end];
            let display = strip_dollar_stock_shell(raw);
            let stripped_shell = display.len() < raw.len();
            let out_start = out.len();
            out.push_str(display);
            let out_end = out.len();
            if out_end > out_start {
                highlights.push((out_start..out_end, stock_style));
            }
            // 连续 `$股票1$$股票2$正文` 剥离 `$...$` 外壳后若紧贴下一个非空白/非标点字符，补一个视觉间隔空格
            if stripped_shell {
                if let Some(next_ch) = single_line[end..].chars().next() {
                    if !matches!(
                        next_ch,
                        ' ' | '\t'
                            | '，'
                            | '。'
                            | '、'
                            | '！'
                            | '？'
                            | '；'
                            | '：'
                            | ','
                            | '.'
                            | '!'
                            | '?'
                            | ';'
                            | ':'
                            | ')'
                            | '）'
                            | '》'
                            | '】'
                            | ']'
                    ) {
                        out.push(' ');
                    }
                }
            }
            cursor = end;
        }
        if cursor < single_line.len() {
            append_plain_segment_with_kw(
                &single_line[cursor..],
                keyword,
                kw_style,
                &mut out,
                &mut highlights,
            );
        }

        (out, highlights)
    }
}

/// 将任意换行/连续空白压成单空格，供紧凑扫盘流单行展示。
pub fn collapse_whitespace_single_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = true;
    for ch in s.chars() {
        if ch == '\r' || ch == '\n' || ch == '\t' || ch == ' ' {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// 精简 `$华映科技(SZ000536)$` / `$宁德时代$` 外壳为纯股票简称，其余保持原样。
fn strip_dollar_stock_shell(raw: &str) -> &str {
    if let Some(inner) = raw.strip_prefix('$').and_then(|s| s.strip_suffix('$')) {
        if let Some(idx) = inner.find('(') {
            let name = inner[..idx].trim();
            if !name.is_empty() {
                return name;
            }
        }
        let trimmed = inner.trim();
        if !trimmed.is_empty() {
            return trimmed;
        }
    }
    raw
}

fn append_plain_segment_with_kw(
    segment: &str,
    keyword: &str,
    kw_style: HighlightStyle,
    out: &mut String,
    highlights: &mut Vec<(Range<usize>, HighlightStyle)>,
) {
    let kw = keyword.trim();
    if kw.is_empty() {
        out.push_str(segment);
        return;
    }
    let lower_kw = kw.to_lowercase();
    let mut rest = segment;
    while let Some(idx) = rest.to_lowercase().find(&lower_kw) {
        if !rest.is_char_boundary(idx) {
            break;
        }
        let end = (idx + kw.len()).min(rest.len());
        if !rest.is_char_boundary(end) {
            break;
        }
        out.push_str(&rest[..idx]);
        let hs = out.len();
        out.push_str(&rest[idx..end]);
        let he = out.len();
        if he > hs {
            highlights.push((hs..he, kw_style));
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
}

fn build_name_regex(dict: &HashMap<String, String>) -> Option<Regex> {
    let mut names: Vec<&str> = dict
        .keys()
        .map(String::as_str)
        .filter(|k| k.chars().count() >= 2)
        .collect();
    if names.is_empty() {
        return None;
    }
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    let pattern = names
        .into_iter()
        .map(regex::escape)
        .collect::<Vec<_>>()
        .join("|");
    Regex::new(&pattern).ok()
}

fn escape_markdown_plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' => out.push_str("  \n"),
            _ => out.push(ch),
        }
    }
    out
}

fn format_plain_with_keyword(segment: &str, keyword: &str) -> String {
    let kw = keyword.trim();
    if kw.is_empty() {
        return escape_markdown_plain(segment);
    }
    let lower_seg = segment.to_lowercase();
    let lower_kw = kw.to_lowercase();
    if !lower_seg.contains(&lower_kw) {
        return escape_markdown_plain(segment);
    }
    // 使用行内代码样式高亮搜索关键词（gpui-component TextView 会用 accent 底色突出显示）
    let mut out = String::with_capacity(segment.len() + 16);
    let mut rest = segment;
    while let Some(idx) = rest.to_lowercase().find(&lower_kw) {
        if idx > 0 {
            out.push_str(&escape_markdown_plain(&rest[..idx]));
        }
        let end = (idx + kw.len()).min(rest.len());
        if rest.is_char_boundary(idx) && rest.is_char_boundary(end) {
            out.push('`');
            out.push_str(&rest[idx..end].replace('`', "'"));
            out.push('`');
            rest = &rest[end..];
        } else {
            out.push_str(&escape_markdown_plain(rest));
            return out;
        }
    }
    if !rest.is_empty() {
        out.push_str(&escape_markdown_plain(rest));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stock_detection_and_markdown() {
        let dict = IncrementalStockDict::new();
        let ranges = dict.find_stock_ranges("今天重点看中际旭创和$寒武纪(SH688256)$的表现");
        assert_eq!(ranges.len(), 2);
        assert!(ranges[0].2.contains("sz300308"));
        assert!(ranges[1].2.contains("sh688256"));

        let md = dict.to_rich_markdown("中际旭创大涨", "大涨");
        assert!(md.contains("[中际旭创](https://quote.eastmoney.com/sz300308.html)"));
        assert!(md.contains("`大涨`"));
    }

    #[test]
    fn test_inline_styled_runs_single_line_and_non_overlapping() {
        let dict = IncrementalStockDict::new();
        let stock_col: Hsla = gpui_kit::rgb(0xd9383a).into();
        let kw_bg: Hsla = gpui_kit::rgb(0xfff6d9).into();
        let (text, runs) = dict.to_inline_styled_runs(
            "$华映科技(SZ000536)$ 昨天回调\n今天继续盯中际旭创反弹",
            "反弹",
            stock_col,
            kw_bg,
        );
        assert_eq!(text, "华映科技 昨天回调 今天继续盯中际旭创反弹");
        assert_eq!(runs.len(), 3);
        assert_eq!(&text[runs[0].0.clone()], "华映科技");
        assert_eq!(&text[runs[1].0.clone()], "中际旭创");
        assert_eq!(&text[runs[2].0.clone()], "反弹");
        // 确保区间按字节递增且不重叠
        for pair in runs.windows(2) {
            assert!(pair[0].0.end <= pair[1].0.start);
        }

        // 连续 `$股票1$$股票2$正文` 剥壳后自动补齐视觉空格，避免粘连
        let (glued, glued_runs) = dict.to_inline_styled_runs(
            "$北部湾港(SZ000582)$$海欣食品(SZ002702)$昨晚和闺蜜",
            "",
            stock_col,
            kw_bg,
        );
        assert_eq!(glued, "北部湾港 海欣食品 昨晚和闺蜜");
        assert_eq!(glued_runs.len(), 2);
        assert_eq!(&glued[glued_runs[0].0.clone()], "北部湾港");
        assert_eq!(&glued[glued_runs[1].0.clone()], "海欣食品");
    }
}
