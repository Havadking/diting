/* 谛听 · 网页版前端。React 18 + htm（标签模板，零构建），全局 React / ReactDOM / htm 由 index.html 先加载。
 * 数据流：启动 GET /api/snapshot → 整体替换；之后 EventSource(/api/events) 增量追加。见 docs/web-design.md §6。 */
(function () {
  "use strict";
  const { useState, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useCallback } = React;
  const html = htm.bind(React.createElement);

  /* ---------- 常量 ---------- */
  const KINDS = {
    "发帖": { fg: "var(--k-post-fg)", bg: "var(--k-post-bg)" },
    "评论": { fg: "var(--k-reply-fg)", bg: "var(--k-reply-bg)" },
    "转发": { fg: "var(--k-repost-fg)", bg: "var(--k-repost-bg)" },
    "追加": { fg: "var(--k-append-fg)", bg: "var(--k-append-bg)" },
    // 推特下线中，但 core 的 kind 字面量里有这两个，来了也别没配色
    "推文": { fg: "var(--k-reply-fg)", bg: "var(--k-reply-bg)" },
    "转推": { fg: "var(--k-repost-fg)", bg: "var(--k-repost-bg)" },
  };
  const WEEK = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
  const weekday = d => WEEK[new Date(d + "T00:00:00").getDay()];
  const today = () => {
    const d = new Date(), p = n => String(n).padStart(2, "0");
    return d.getFullYear() + "-" + p(d.getMonth() + 1) + "-" + p(d.getDate());
  };
  const userInitial = name => {
    if (!name) return "?";
    const clean = String(name).trim().replace(/^[@#\s]+/, "");
    const chars = Array.from(clean);
    return (chars[0] || "?").toUpperCase();
  };

  /* ---------- 小图标 ---------- */
  const svg = (inner, fill) => html`<svg viewBox="0 0 24 24" fill=${fill || "none"} stroke=${fill ? "none" : "currentColor"} stroke-width="2" stroke-linecap="round" stroke-linejoin="round" dangerouslySetInnerHTML=${{ __html: inner }}/>`;
  const I = {
    menu: svg('<path d="M4 7h16M4 12h16M4 17h16"/>'),
    chev: svg('<path d="M6 9l6 6 6-6"/>'),
    mute: svg('<path d="M13.7 21a2 2 0 0 1-3.4 0M18.6 13A17 17 0 0 1 18 8a6 6 0 0 0-9.3-5M6.3 6.3A6 6 0 0 0 6 8c0 7-3 9-3 9h14M1 1l22 22"/>'),
    eyeOff: svg('<path d="M17.9 17.9A10 10 0 0 1 12 20c-7 0-11-8-11-8a18 18 0 0 1 5.1-5.9M9.9 4.2A9 9 0 0 1 12 4c7 0 11 8 11 8a18 18 0 0 1-2.2 3.2M14.1 14.1a3 3 0 1 1-4.2-4.2M1 1l22 22"/>'),
    pause: svg('<rect x="6" y="5" width="4" height="14" rx="1"/><rect x="14" y="5" width="4" height="14" rx="1"/>'),
    play: svg('<path d="M7 5v14l12-7z"/>', "currentColor"),
    gear: svg('<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/>'),
    trash: svg('<path d="M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14"/>'),
    bell: svg('<path d="M18 8a6 6 0 0 0-12 0c0 7-3 9-3 9h18s-3-2-3-9M13.7 21a2 2 0 0 1-3.4 0"/>'),
    moon: svg('<path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/>'),
    sun: svg('<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>'),
    power: svg('<path d="M18.4 6.6a9 9 0 1 1-12.8 0M12 2v10"/>'),
    down: svg('<path d="M12 5v14M5 12l7 7 7-7"/>'),
    doc: svg('<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6M16 13H8M16 17H8M10 9H8"/>'),
    check: svg('<path d="M20 6L9 17l-5-5"/>'),
    spark: svg('<path d="M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8zM5 3v4M3 5h4M19 17v4M17 19h4"/>'),
    left: svg('<path d="M15 18l-6-6 6-6"/>'),
    right: svg('<path d="M9 18l6-6-6-6"/>'),
    more: svg('<circle cx="5" cy="12" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="19" cy="12" r="2"/>', "currentColor"),
    expand: svg('<path d="M8 3H3v5M16 3h5v5M8 21H3v-5M16 21h5v-5"/>'),
    shrink: svg('<path d="M3 8h5V3M21 8h-5V3M3 16h5v5M21 16h-5v5"/>'),
    rows: svg('<path d="M4 6h16M4 12h16M4 18h16"/>'),
    cards: svg('<rect x="4" y="4" width="16" height="6" rx="1.5"/><rect x="4" y="14" width="16" height="6" rx="1.5"/>'),
    search: svg('<circle cx="11" cy="11" r="7"/><path d="M21 21l-4.35-4.35"/>'),
    x: svg('<path d="M18 6L6 18M6 6l12 12"/>'),
    chart: svg('<path d="M3 3v18h18M7 15l4-5 3 3 5-7"/>'),
    volume: svg('<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07M19.07 4.93a10 10 0 0 1 0 14.14"/>'),
    chat: svg('<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>'),
    volumeX: svg('<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><line x1="23" y1="9" x2="17" y2="15"/><line x1="17" y1="9" x2="23" y2="15"/>'),
  };

  // 提示音全部用 Web Audio 现场合成，绝不引入音频文件（离线、零体积）。
  // 每个音色是若干个音符 [波形, 起始频率, 结束频率, 起始秒, 时长, 峰值]，峰值按「音量 100% 时」设计
  const SOUNDS = [
    ["ding", "清脆", [["sine", 880, 1760, 0, 0.3, 0.9]]],
    ["double", "双响", [["sine", 1047, 1047, 0, 0.18, 0.8], ["sine", 1319, 1319, 0.15, 0.3, 0.8]]],
    ["chime", "三连音", [["triangle", 1047, 1047, 0, 0.35, 0.9], ["triangle", 1319, 1319, 0.1, 0.35, 0.9], ["triangle", 1568, 1568, 0.2, 0.5, 0.9]]],
    ["bell", "铜铃", [["sine", 660, 660, 0, 1.4, 0.7], ["sine", 1822, 1822, 0, 0.8, 0.3], ["sine", 3300, 3300, 0, 0.4, 0.15]]],
    ["coin", "金币", [["square", 988, 988, 0, 0.09, 0.35], ["square", 1319, 1319, 0.08, 0.4, 0.35]]],
    ["drop", "水滴", [["sine", 1400, 320, 0, 0.18, 1]]],
    ["alert", "警报", [["square", 880, 880, 0, 0.14, 0.35], ["square", 660, 660, 0.15, 0.14, 0.35], ["square", 880, 880, 0.3, 0.14, 0.35], ["square", 660, 660, 0.45, 0.2, 0.35]]],
  ];
  const SOUND_IDS = SOUNDS.map(x => x[0]);
  let audioCtx = null, audioOut = null;
  function playSound(name = "ding", volume = 0.8) {
    try {
      const AudioContext = window.AudioContext || window.webkitAudioContext;
      if (!AudioContext) return;
      if (!audioCtx) {
        audioCtx = new AudioContext();
        // 压缩器兜底：多个音符叠加、音量拉满时不爆音
        audioOut = audioCtx.createDynamicsCompressor();
        audioOut.connect(audioCtx.destination);
      }
      if (audioCtx.state === "suspended") audioCtx.resume();
      const notes = (SOUNDS.find(x => x[0] === name) || SOUNDS[0])[2];
      const vol = Math.max(0, Math.min(1, volume));
      if (!vol) return;
      const now = audioCtx.currentTime;
      for (const [type, f0, f1, t, dur, peak] of notes) {
        const osc = audioCtx.createOscillator();
        const gain = audioCtx.createGain();
        osc.type = type;
        osc.frequency.setValueAtTime(f0, now + t);
        if (f1 !== f0) osc.frequency.exponentialRampToValueAtTime(f1, now + t + Math.min(0.12, dur * 0.6));
        gain.gain.setValueAtTime(0.0001, now + t);
        gain.gain.linearRampToValueAtTime(peak * vol, now + t + 0.005);
        gain.gain.exponentialRampToValueAtTime(0.0001, now + t + dur);
        osc.connect(gain);
        gain.connect(audioOut);
        osc.start(now + t);
        osc.stop(now + t + dur + 0.02);
      }
    } catch (e) {}
  }

  // 语音播报：使用浏览器内置 SpeechSynthesis（离线、零外部请求），自动挑选中文音色
  let zhVoice = null;
  function pickZhVoice() {
    if (!("speechSynthesis" in window)) return null;
    const vs = window.speechSynthesis.getVoices() || [];
    zhVoice = vs.find(v => /^zh[-_]CN$/i.test(v.lang) && v.localService)
           || vs.find(v => /^zh[-_]CN$/i.test(v.lang))
           || vs.find(v => /^zh/i.test(v.lang))
           || null;
    return zhVoice;
  }
  if ("speechSynthesis" in window) {
    pickZhVoice();
    if (window.speechSynthesis.addEventListener) {
      window.speechSynthesis.addEventListener("voiceschanged", pickZhVoice);
    } else {
      window.speechSynthesis.onvoiceschanged = pickZhVoice;
    }
  }
  function stopSpeech() {
    try { if ("speechSynthesis" in window) window.speechSynthesis.cancel(); } catch (e) {}
  }
  function speakText(text, { volume = 0.8, rate = 1.0, interrupt = false } = {}) {
    try {
      if (!("speechSynthesis" in window) || !text) return false;
      const vol = Math.max(0, Math.min(1, volume));
      if (!vol) return false;
      if (interrupt) window.speechSynthesis.cancel();
      const utt = new SpeechSynthesisUtterance(text);
      utt.lang = "zh-CN";
      const v = zhVoice || pickZhVoice();
      if (v) utt.voice = v;
      utt.volume = vol;
      utt.rate = Math.max(0.5, Math.min(2, rate || 1.0));
      window.speechSynthesis.speak(utt);
      return true;
    } catch (e) { return false; }
  }
  function formatEntrySpeech(it) {
    const { body } = splitCtx(it);
    let clean = String(body || "")
      .replace(/\$([^\$\r\n\(\)]+?)\((?:[A-Za-z]{2})?\d{6}\)\$/g, "$1")
      .replace(/https?:\/\/\S+/g, "")
      .replace(/\s+/g, " ")
      .trim();
    if (!clean || clean === "(无正文)" || clean === "(图片)") {
      const n = (it.images && it.images.length) || 0;
      clean = n > 1 ? `发了${n}张图片` : n === 1 ? "发了一张图片" : "有一条新动态";
    } else if (clean.length > 180) {
      clean = clean.slice(0, 180) + "……";
    }
    const bar = it.bar && it.bar !== "—" ? it.bar.replace(/吧$/, "") : "";
    const prefix = `${it.name || ""}${it.kind || "动态"}${bar ? "，" + bar : ""}`;
    return `${prefix}：${clean}`;
  }

  function highlight(text, kw) {
    if (!kw || !text) return text;
    const str = String(text);
    const escaped = kw.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const parts = str.split(new RegExp(`(${escaped})`, "gi"));
    if (parts.length <= 1) return text;
    return parts.map((part, i) =>
      part.toLowerCase() === kw.toLowerCase() ? html`<mark class="kw" key=${i}>${part}</mark>` : part
    );
  }

  /* ---------- 股票代码/名称自动识别与行情联动增强 ---------- */
  const POPULAR_STOCKS = {
    // 光模块 / CPO / AI硬件
    "中际旭创": "300308", "新易盛": "300502", "天孚通信": "300394", "工业富联": "601138",
    "中科曙光": "603019", "浪潮信息": "000977", "软通动力": "301236", "胜宏科技": "300476",
    // 芯片 / 半导体 / 算力
    "寒武纪": "688256", "海光信息": "688041", "中芯国际": "688981", "北方华创": "002371",
    "兆易创新": "603986", "韦尔股份": "603501", "澜起科技": "688008",
    // 新能源 / 电池 / 汽车
    "宁德时代": "300750", "比亚迪": "002594", "赛力斯": "601127", "长安汽车": "000625",
    "江淮汽车": "600418", "长城汽车": "601633", "亿纬锂能": "300014",
    // 白酒 / 消费
    "贵州茅台": "600519", "五粮液": "000858", "泸州老窖": "000568", "山西汾酒": "600809",
    // 券商 / 金融
    "东方财富": "300059", "同花顺": "300033", "指南针": "300803", "中信证券": "600030",
    "中国平安": "601318", "招商银行": "600036",
    // 消费电子 / PCB / 铜箔材料
    "立讯精密": "002475", "歌尔股份": "002241", "沪电股份": "002463", "生益科技": "600183",
    "铜冠铜箔": "301217", "德福科技": "301511", "致尚科技": "301486", "金牛化工": "600722",
    "莲花控股": "600186", "诺德股份": "600110", "桂林旅游": "000978",
    // 资源 / 红利
    "紫金矿业": "601899", "洛阳钼业": "603993", "长江电力": "600900", "中国神华": "601088",
    "中国移动": "600941", "中国海油": "600938", "药明康德": "603259",
    // 核心指数
    "上证指数": "000001", "沪深300": "000300", "创业板指": "399006", "科创50": "000688"
  };

  function getMarket(code) {
    if (!code || code.length !== 6) return "sh";
    if (/^(?:60[0135]|68[89]|900|51|56|58)/.test(code)) return "sh";
    if (/^(?:00[0123]|30[01]|200|15|16)/.test(code)) return "sz";
    if (/^(?:920|8[378]|43)/.test(code)) return "bj";
    return "sh";
  }

  function getStockQuoteUrl(code, market) {
    const m = (market || getMarket(code)).toLowerCase();
    if (m === "bj") return `https://quote.eastmoney.com/concept/bj${code}.html`;
    return `https://quote.eastmoney.com/${m}${code}.html`;
  }

  function parseStockMatch(matchText, stockDict) {
    if (!matchText) return null;
    // 1. $Name(Code)$ 如 $莲花控股(SH600186)$
    let m = /^\$([^\$\r\n\(\)]+?)\((?:([A-Za-z]{2}))?(\d{6})\)\$$/.exec(matchText);
    if (m) {
      const [, name, market, code] = m;
      return { text: matchText, name: name.trim(), code, market: market || getMarket(code) };
    }
    // 2. Name(Code) / Name（Code） 如 莲花控股(600186) 或 德福科技（SZ301511）
    m = /^([^\r\n\(\)（）]+?)[（\(](?:([A-Za-z]{2}))?(\d{6})[）\)]$/.exec(matchText);
    if (m) {
      const [, name, market, code] = m;
      return { text: matchText, name: name.trim(), code, market: market || getMarket(code) };
    }
    // 3. $Code$ 如 $SH600186$ 或 $600186$
    m = /^\$(?:([A-Za-z]{2}))?(\d{6})\$$/.exec(matchText);
    if (m) {
      const [, market, code] = m;
      return { text: matchText, name: "", code, market: market || getMarket(code) };
    }
    // 4. $Name$ 如 $莲花控股$
    m = /^\$([^\$\r\n]+?)\$$/.exec(matchText);
    if (m && stockDict && stockDict[m[1].trim()]) {
      const name = m[1].trim();
      const code = stockDict[name];
      return { text: matchText, name, code, market: getMarket(code) };
    }
    // 5. SH600186 / SZ301217
    m = /^([A-Za-z]{2})(\d{6})$/.exec(matchText);
    if (m) return { text: matchText, name: "", code: m[2], market: m[1] };
    // 6. 600186.SH / 301217.SZ
    m = /^(\d{6})\.([A-Za-z]{2})$/.exec(matchText);
    if (m) return { text: matchText, name: "", code: m[1], market: m[2] };
    // 7. 纯 6 位 A 股证券代码
    m = /^(\d{6})$/.exec(matchText);
    if (m) return { text: matchText, name: "", code: m[1], market: getMarket(m[1]) };
    // 8. 字典中的股票名称/吧名
    if (stockDict && stockDict[matchText]) {
      const code = stockDict[matchText];
      return { text: matchText, name: matchText, code, market: getMarket(code) };
    }
    return null;
  }

  function buildStockRegex(stockDict) {
    const names = Object.keys(stockDict || {}).filter(k => k.length >= 2).sort((a, b) => b.length - a.length);
    const namePattern = names.map(n => n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|");
    const patterns = [
      "(\\$[^\\$\\r\\n\\(\\)]+?\\((?:[A-Za-z]{2})?\\d{6}\\)\\$)",
      "([\\u4e00-\\u9fa5A-Za-z0-9]{2,8}[（\\(](?:[A-Za-z]{2})?\\d{6}[）\\)])",
      "(\\$[^\\$\\r\\n]{2,12}\\$)",
      "(?<![0-9a-zA-Z])((?:SH|SZ|BJ)\\d{6})(?![0-9a-zA-Z])",
      "(?<![0-9a-zA-Z])(\\d{6}\\.(?:SH|SZ|BJ))(?![0-9a-zA-Z])",
      "(?<![0-9a-zA-Z])(60[0135]\\d{3}|68[89]\\d{3}|00[0123]\\d{3}|30[01]\\d{3}|920\\d{3}|8[37]\\d{4}|43\\d{4}|51\\d{4}|15\\d{4}|16\\d{4})(?![0-9a-zA-Z])"
    ];
    if (namePattern) patterns.push("(" + namePattern + ")");
    return new RegExp(patterns.join("|"), "gi");
  }

  function renderRichContent(text, kw, stockDict, stockRegex) {
    if (!text) return "";
    if (!stockRegex) return highlight(text, kw);

    const elements = [];
    let lastIdx = 0;
    let m;
    stockRegex.lastIndex = 0;

    while ((m = stockRegex.exec(text)) !== null) {
      if (m.index > lastIdx) {
        elements.push(highlight(text.slice(lastIdx, m.index), kw));
      }
      const matchText = m[0];
      const info = parseStockMatch(matchText, stockDict);
      if (info && info.code) {
        const url = getStockQuoteUrl(info.code, info.market);
        const isTag = matchText.startsWith("$") && matchText.endsWith("$");
        const tip = info.name
          ? `查看 ${info.name} (${info.code}) 东方财富个股行情 ↗`
          : `查看 ${info.code} 东方财富个股行情 ↗`;
        elements.push(html`
          <a class=${"stock-link" + (isTag ? " stock-tag" : "")}
             href=${url}
             target="_blank"
             rel="noopener"
             title=${tip}
             key=${m.index}
             onClick=${e => e.stopPropagation()}>
            ${highlight(matchText, kw)}
          </a>
        `);
      } else {
        elements.push(highlight(matchText, kw));
      }
      lastIdx = stockRegex.lastIndex;
    }

    if (lastIdx < text.length) {
      elements.push(highlight(text.slice(lastIdx), kw));
    }

    return elements.length === 1 ? elements[0] : elements;
  }



  /* ---------- 正文里的上下文前缀拆分 ----------
   * core._add_item 把上下文拼进 content：`[评论《xx》] 正文` / `[转发自 某人《xx》] 正文` / `[转推自 某人] 正文`。
   * DB 结构不改，前端拆出来单独渲染成一条小 ctx 条。 */
  const CTX_RE = /^\[(评论|转发自|转推自)\s*([^《\]]*?)\s*(?:《([\s\S]*?)》)?\]\s*([\s\S]*)$/;
  function splitCtx(it) {
    const m = CTX_RE.exec(it.content || "");
    if (!m) return { ctx: null, body: it.content || "" };
    const [, verb, who, title, body] = m;
    const label = verb === "评论" ? "评论" : (verb + (who ? " " + who : ""));
    return { ctx: { label, title: title || "" }, body };
  }

  /* ---------- 配图 ----------
   * 条目里的 images 是图床上的远程地址；页面一律走本机 /img 接口（后端负责下载到 images/ 并缓存），
   * 所以浏览器 Network 面板里看不到任何外部请求，断网也能看已经缓存过的图。
   * 收起时显示一排缩略图，点开是灯箱大图，多图可以左右切、Esc 关闭。 */
  const imgSrc = url => "/img?u=" + encodeURIComponent(url);

  function Thumb({ url, onOpen }) {
    const [bad, setBad] = useState(false);
    if (bad) {
      return html`<button class="im-bad" title="图片没取到，点击重试"
                      onClick=${e => { e.stopPropagation(); setBad(false); }}>图片未加载</button>`;
    }
    return html`<button class="im" title="点开看大图" onClick=${e => { e.stopPropagation(); onOpen(); }}>
      <img src=${imgSrc(url)} alt="" loading="lazy" decoding="async" onError=${() => setBad(true)}/>
    </button>`;
  }

  function ImageStrip({ images, open, onOpen }) {
    if (!images || !images.length) return null;
    // 收起时最多 4 张、展开 9 张（一条动态后端最多存 9 张），多的用 +N 角标提示
    const limit = open ? 9 : 4;
    const shown = images.slice(0, limit);
    const rest = images.length - shown.length;
    return html`<div class="imgs">
      ${shown.map((u, i) => html`
        <span class="imwrap" key=${u}>
          <${Thumb} url=${u} onOpen=${() => onOpen(images, i)}/>
          ${rest > 0 && i === shown.length - 1 && html`<span class="im-more">+${rest}</span>`}
        </span>`)}
    </div>`;
  }

  function Lightbox({ state, onClose, onIndex }) {
    const { images, index } = state;
    const total = images.length;
    const [bad, setBad] = useState(false);
    useEffect(() => { setBad(false); }, [index]);
    useEffect(() => {
      const h = e => {
        if (e.key === "Escape") onClose();
        else if (e.key === "ArrowLeft" && index > 0) onIndex(index - 1);
        else if (e.key === "ArrowRight" && index < total - 1) onIndex(index + 1);
      };
      window.addEventListener("keydown", h);
      return () => window.removeEventListener("keydown", h);
    }, [index, total, onClose, onIndex]);
    const stop = e => e.stopPropagation();
    return html`
      <div class="lightbox" role="dialog" aria-modal="true" aria-label="配图大图" onClick=${onClose}>
        <button class="lightbox-x" title="关闭 (Esc)" onClick=${e => { stop(e); onClose(); }}>${I.x}</button>
        ${index > 0 && html`<button class="lightbox-nav prev" title="上一张 (←)" onClick=${e => { stop(e); onIndex(index - 1); }}>${I.left}</button>`}
        ${bad
          ? html`<div class="lightbox-bad" onClick=${stop}>图片没取到<br/><span>图床可能拒绝访问，或者这张图已经删了</span></div>`
          : html`<img class="lightbox-img" src=${imgSrc(images[index])} alt="" onClick=${stop} onError=${() => setBad(true)}/>`}
        ${index < total - 1 && html`<button class="lightbox-nav next" title="下一张 (→)" onClick=${e => { stop(e); onIndex(index + 1); }}>${I.right}</button>`}
        <div class="lightbox-cnt">${index + 1} / ${total}</div>
      </div>`;
  }

  /* ---------- store ---------- */
  const initial = { items: [], keys: new Set(), status: { text: "连接中…", running: false, last_check: "" },
                    users: [], groups: [], config: {}, connected: false, loaded: false, quit: false, hasMore: false,
                    market: null };   // 大盘条数据，形状见 docs/market-strip-design.md §5；null = 还没收到
  const byTime = (a, b) => (a.time < b.time ? -1 : a.time > b.time ? 1 : (a.key < b.key ? -1 : 1));
  function mergeItems(items, keys, incoming) {
    let changed = false;
    const next = items.slice(), nk = new Set(keys);
    for (const e of incoming) {
      if (!e || !e.key || nk.has(e.key)) continue;
      nk.add(e.key); next.push(e); changed = true;
    }
    if (!changed) return null;
    next.sort(byTime);
    return { items: next, keys: nk };
  }
  function reducer(s, a) {
    switch (a.type) {
      case "snapshot": {
        const items = (a.data.items || []).slice().sort(byTime);
        // 重连补漏时保留已经翻出来的更早历史：快照只覆盖最近 N 条，用 merge 而不是整体替换
        const m = s.loaded ? mergeItems(s.items, s.keys, items) : null;
        return { ...s, items: m ? m.items : items, keys: m ? m.keys : new Set(items.map(i => i.key)),
                 status: a.data.status || s.status, users: a.data.users || [], groups: a.data.groups || [],
                 config: a.data.config || {}, market: a.data.market || s.market,
                 loaded: true, hasMore: s.loaded ? s.hasMore : !!a.data.has_more };
      }
      case "append": {
        const m = mergeItems(s.items, s.keys, a.items);
        return m ? { ...s, ...m } : s;
      }
      case "older": {
        const m = mergeItems(s.items, s.keys, a.items);
        return { ...s, ...(m || {}), hasMore: a.hasMore };
      }
      case "status": return { ...s, status: a.status };
      case "market": return { ...s, market: a.market };
      case "cleared": return { ...s, items: [], keys: new Set(), hasMore: true };
      case "connected": return { ...s, connected: a.value };
      case "config": return { ...s, users: a.users || s.users, groups: a.groups || s.groups };
      case "quit": return { ...s, quit: true, connected: false };
      default: return s;
    }
  }

  // 侧栏里「未分组」这一桶的筛选值；用全角括号避免和用户自己起的组名撞上
  const UNGROUPED = "（未分组）";
  const PALETTE = [
    ["胭脂", "#C02C38"], ["朱红", "#ED5126"], ["橘橙", "#F97D1C"], ["土黄", "#D6A01D"],
    ["赭石", "#9A6A3A"], ["草绿", "#6A8C2C"], ["孔雀绿", "#229453"], ["竹绿", "#1BA784"],
    ["翠蓝", "#1E9EB3"], ["群青", "#1772B4"], ["宝蓝", "#4B5CC4"], ["雪青", "#8076A3"],
    ["青莲", "#8B2671"], ["品红", "#EF3473"], ["海棠", "#DB5A6B"], ["青灰", "#5A6E7F"],
  ];

  async function post(path, body) {
    const r = await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" },
                                  body: JSON.stringify(body || {}) });
    let d = {};
    try { d = await r.json(); } catch (e) {}
    if (!r.ok || d.ok === false) throw new Error(d.error || ("HTTP " + r.status));
    return d;
  }

  async function fetchSnapshot(dispatch) {
    const r = await fetch("/api/snapshot", { cache: "no-store" });
    if (!r.ok) throw new Error("snapshot " + r.status);
    dispatch({ type: "snapshot", data: await r.json() });
  }

  /* ---------- localStorage 小工具（私有窗口/禁存储时 accessor 会抛，全部包起来） ---------- */
  const store = {
    get(k, dflt) { try { const v = localStorage.getItem(k); return v === null ? dflt : JSON.parse(v); } catch (e) { return dflt; } },
    set(k, v) { try { localStorage.setItem(k, JSON.stringify(v)); } catch (e) {} },
  };
  const NEW_MARK_MS = 3000;   // 「新」角标 + 高亮保留多久
  const THEMES = ["system", "light", "dark"];
  const applyTheme = t => {
    const root = document.documentElement;
    if (t === "light" || t === "dark") root.setAttribute("data-theme", t); else root.removeAttribute("data-theme");
  };
  const isDarkNow = t => t === "dark" || (t === "system" && window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches);
  const BOTTOM_SLACK = 40;    // 距底部多少像素以内算"在底部"

  /* ---------- 组件 ---------- */
  function Card({ it, color, open, isNew, dense, onToggle, kw, stockDict, stockRegex, onOpenImage }) {
    const k = KINDS[it.kind] || KINDS["发帖"];
    const { ctx, body } = useMemo(() => splitCtx(it), [it]);
    const cls = ["card", open && "open", isNew && "new", it.kind === "追加" && "append"].filter(Boolean).join(" ");
    const style = color ? { "--uc": color } : undefined;
    const hasQuoteImgs = !!(it.quote_images && it.quote_images.length);
    const hasQuote = !!(it.quote_text || hasQuoteImgs);
    const titleTip = !open ? `${it.name} [${it.kind}] ${it.bar && it.bar !== "—" ? "· " + it.bar : ""}: ${it.content || ""}`
                              + (hasQuote ? `\n↳ 回复 ${it.quote_user || "股友"}：${it.quote_text || ""}${hasQuoteImgs ? (it.quote_text ? " [图]" : "[图]") : ""}` : "") : undefined;
    // 纯配图动态的正文是占位符（后端写 "(图片)"），有图就别再显示这句
    const bodyText = it.images && it.images.length && (body === "(无正文)" || body === "(图片)") ? "" : body;

    const barCode = useMemo(() => {
      if (it.link) {
        const m = /news,(\d{6})/i.exec(it.link);
        if (m) return m[1];
      }
      if (it.bar && stockDict && stockDict[it.bar]) return stockDict[it.bar];
      return "";
    }, [it.link, it.bar, stockDict]);
    const barUrl = barCode ? getStockQuoteUrl(barCode) : null;
    // 紧凑模式收起时是两行：上行元信息（上下文挤进 head、「评论」字样 pill 已经表达就省掉），下行正文
    const inlineCtx = dense && !open;
    const ctxEl = ctx && (inlineCtx
      ? html`<span class="ctx">${ctx.label !== "评论" && ctx.label + " "}${ctx.title && html`<b>《${renderRichContent(ctx.title, kw, stockDict, stockRegex)}》</b>`}${hasQuote && html`<span class="ctx-more"> · 回复 ${it.quote_user || "股友"}${hasQuoteImgs && " [图]"}</span>`}</span>`
      : html`<div class="ctx">${ctx.label}${ctx.title && html`<b>《${renderRichContent(ctx.title, kw, stockDict, stockRegex)}》</b>`}${hasQuote && html`<span class="ctx-more">· 回复 ${it.quote_user || "股友"}${hasQuoteImgs && " [图]"}</span>`}</div>`);

    return html`
      <div class=${cls} style=${style} tabIndex="0" onClick=${onToggle} data-key=${it.key} title=${titleTip}
           onKeyDown=${e => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), onToggle())}>
        <div class="stripe"/>
        <div class="body">
          <div class="head">
            <span class="uname">${highlight(it.name, kw)}</span>
            <span class="pill" style=${{ "--kbg": k.bg, "--kfg": k.fg }}>${it.kind}</span>
            ${it.bar && it.bar !== "—" && (barUrl ? html`
              <a class="bar stock-bar-link" href=${barUrl} target="_blank" rel="noopener"
                 title=${"查看 " + it.bar + " 东方财富行情 ↗"} onClick=${e => e.stopPropagation()}>
                ${highlight(it.bar, kw)}
              </a>` : html`<span class="bar">${highlight(it.bar, kw)}</span>`)}
            ${inlineCtx && ctxEl}
            <time class="t" dateTime=${it.time}>${it.time.slice(11, 16)}</time>
          </div>
          ${!inlineCtx && ctxEl}
          ${open && hasQuote && html`
            <blockquote class="quote" title="被回复的评论">
              <span class="qwho">${it.quote_user || "股友"}：</span>${it.quote_text && renderRichContent(it.quote_text, kw, stockDict, stockRegex)}
              <${ImageStrip} images=${it.quote_images} open=${open} onOpen=${onOpenImage}/>
            </blockquote>`}
          <div class="txt">${renderRichContent(bodyText, kw, stockDict, stockRegex)}</div>
          <${ImageStrip} images=${it.images} open=${open} onOpen=${onOpenImage}/>
          ${open && html`
            <div class="foot">
              ${it.link && html`<a href=${it.link} target="_blank" rel="noopener" onClick=${e => e.stopPropagation()}>打开原帖 ↗</a>`}
              ${barUrl && html`<a href=${barUrl} target="_blank" rel="noopener" onClick=${e => e.stopPropagation()}>行情 ↗</a>`}
              <span>${it.time}</span>
              <span>${it.key}</span>
            </div>`}
        </div>
      </div>`;
  }

  function UnreadDivider({ time, onClear }) {
    return html`
      <div class="unread-divider" role="separator" aria-label="上次看到这里">
        <span class="line"/>
        <span class="badge">🔴 上次看到这里${time ? " (" + time + ")" : ""}</span>
        <span class="line"/>
        <button class="clear-btn" title="清除未读标记" onClick=${onClear}>✕</button>
      </div>`;
  }

  function DateGroup({ date, list, isToday, collapsed, onToggle, colorOf, openKey, setOpenKey, newKeys, dense, kw, firstUnreadKey, dividerTime, onClearDivider, stockDict, stockRegex, onOpenImage }) {
    return html`
      <section>
        <div class="dhead">
          <button onClick=${onToggle}>
            <span class=${"chev" + (collapsed ? " closed" : "")}>${I.chev}</span>
            <span class="d">${isToday ? "今天" : date}</span>
            <span class="wk">${weekday(date)}${isToday ? " · " + date : ""}</span>
          </button>
          <span class="n">${list.length}</span>
          <span class="rule"/>
        </div>
        ${!collapsed && html`
          <div class="cards">
            ${list.map(it => html`
              <${React.Fragment} key=${it.key}>
                ${it.key === firstUnreadKey && html`<${UnreadDivider} time=${dividerTime} onClear=${onClearDivider}/>`}
                <${Card} it=${it} color=${colorOf(it.name)} open=${openKey === it.key} isNew=${newKeys.has(it.key)} dense=${dense}
                         kw=${kw} stockDict=${stockDict} stockRegex=${stockRegex} onOpenImage=${onOpenImage}
                         onToggle=${() => setOpenKey(k => (k === it.key ? null : it.key))}/>
              </${React.Fragment}>`)}
          </div>`}
      </section>`;
  }


  function Toast({ msg }) {
    return msg ? html`<div class=${"toast" + (msg.kind === "error" ? " error" : "")} role="status">${msg.text}</div>` : null;
  }

  function Drawer({ users, groups, config, sound, onToggleSound, soundName, onSoundName, soundVol, onSoundVol, ttsRate, onTtsRate, onClose, onSaved, toast }) {
    // 抽屉里编辑的是用户自己选的色（own_color），不是含组色的生效色；生效色只用来预览
    const fromUsers = us => Object.fromEntries(us.map(u => [String(u.uid), { ...u, color: u.own_color || null }]));
    const [pend, setPend] = useState(() => fromUsers(users));
    // 分组表也是"待保存"状态：改名/删组会连带改 pend 里用户的 group，一起随「保存设置」提交
    const [pendGroups, setPendGroups] = useState(() => groups.map(g => ({ ...g })));
    const [newGroup, setNewGroup] = useState("");
    useEffect(() => { setPendGroups(groups.map(g => ({ ...g }))); }, [groups]);
    const updGroup = (i, patch) => setPendGroups(gs => gs.map((g, j) => j === i ? { ...g, ...patch } : g));
    const renameGroup = (i, name) => {
      const old = pendGroups[i].name;
      updGroup(i, { name });
      setPend(p => Object.fromEntries(Object.entries(p).map(([k, u]) => [k, u.group === old ? { ...u, group: name } : u])));
    };
    const delGroup = i => {
      const g = pendGroups[i];
      const n = Object.values(pend).filter(u => u.group === g.name).length;
      if (n && !window.confirm("删除分组「" + g.name + "」？其中 " + n + " 位用户会变成未分组（用户本身不会被删）。")) return;
      setPendGroups(gs => gs.filter((_, j) => j !== i));
      setPend(p => Object.fromEntries(Object.entries(p).map(([k, u]) => [k, u.group === g.name ? { ...u, group: null } : u])));
    };
    const moveGroup = (i, d) => setPendGroups(gs => {
      const j = i + d; if (j < 0 || j >= gs.length) return gs;
      const n = gs.slice(); [n[i], n[j]] = [n[j], n[i]]; return n;
    });
    const addGroup = () => {
      const name = newGroup.trim();
      if (!name) return;
      if (name.length > 20) return toast("分组名最多 20 字", "error");
      if (pendGroups.some(g => g.name === name)) return toast("已有同名分组", "error");
      setPendGroups(gs => [...gs, { name, color: null }]);
      setNewGroup("");
    };
    const [pollSec, setPollSec] = useState(config.poll_interval_seconds || 60);
    const [appendSec, setAppendSec] = useState(config.append_check_interval_seconds || 300);
    const [uidInput, setUidInput] = useState("");
    const [nameInput, setNameInput] = useState("");
    const [addSrc, setAddSrc] = useState("guba");   // 添加到哪个来源：guba 股吧 / ths 同花顺
    const [probing, setProbing] = useState(false);
    const [adding, setAdding] = useState(false);
    const [saving, setSaving] = useState(false);

    useEffect(() => { setPend(fromUsers(users)); }, [users]);
    // 用户所在分组的组色（按抽屉里未保存的分组表算），用于预览和「默认」色块的文案
    const groupColorOf = g => { const x = g && pendGroups.find(p => p.name === g); return (x && x.color) || null; };

    const upd = (uid, patch) => setPend(p => ({ ...p, [uid]: { ...p[uid], ...patch } }));

    useEffect(() => {
      const h = e => e.key === "Escape" && onClose();
      window.addEventListener("keydown", h); return () => window.removeEventListener("keydown", h);
    }, [onClose]);

    // 同花顺可以直接粘贴帖子 / 个人主页链接，由后端解析成数字 UID 和昵称
    const resolveUser = async (u) => {
      const r = await fetch("/api/probe_user?source=" + addSrc + "&uid=" + encodeURIComponent(u));
      const d = await r.json();
      if (!d.ok) throw new Error(d.error || "探测失败");
      return d.user;
    };

    const probeUser = async () => {
      const u = uidInput.trim();
      if (!u || (addSrc === "guba" && !/^\d+$/.test(u))) return toast("请输入合法的纯数字 UID", "error");
      setProbing(true);
      try {
        const info = await resolveUser(u);
        setUidInput(info.uid);
        setNameInput(info.name || "");
        toast("已获取到昵称: " + info.name);
      } catch (e) {
        toast("获取昵称失败：" + e.message, "error");
      } finally { setProbing(false); }
    };

    const addUser = async () => {
      let u = uidInput.trim();
      if (!u || (addSrc === "guba" && !/^\d+$/.test(u))) return toast("请输入合法的纯数字 UID", "error");
      setAdding(true);
      try {
        let name = nameInput.trim();
        if (!/^\d+$/.test(u)) {   // 同花顺粘的是链接：先解析
          const info = await resolveUser(u);
          u = info.uid; name = name || info.name || "";
        }
        if (users.some(x => String(x.uid) === u && (x.source || "guba") === addSrc)) {
          toast("该 UID 已经在关注列表中", "error"); return;
        }
        await post("/api/users/manage", {
          action: "add",
          user: { uid: u, name: name || undefined, source: addSrc }
        });
        toast("已成功添加关注用户");
        setUidInput("");
        setNameInput("");
        onSaved && onSaved();
      } catch (e) {
        toast("添加失败：" + e.message, "error");
      } finally { setAdding(false); }
    };

    const delUser = async (u) => {
      if (!window.confirm("确定取消关注 " + u.name + " (" + u.uid + ")？")) return;
      try {
        await post("/api/users/manage", { action: "delete", uid: String(u.uid), source: u.source || "guba" });
        toast("已取消关注 " + u.name);
        onSaved && onSaved();
      } catch (e) {
        toast("删除失败：" + e.message, "error");
      }
    };

    const save = async () => {
      setSaving(true);
      try {
        await post("/api/users/manage", {
          action: "update_all",
          users: Object.values(pend).map(u => ({
            uid: String(u.uid),
            name: (u.name || "").trim(),
            color: u.color || null,
            group: u.group || null,
            mute: !!u.mute,
            hidden: !!u.hidden,
            tts: !!u.tts,
            check_appends: !!u.check_appends,
            sound: u.sound || null
          })),
          groups: pendGroups.map(g => ({ name: g.name.trim(), color: g.color || null })).filter(g => g.name),
          config: {
            poll_interval_seconds: Number(pollSec) || 60,
            append_check_interval_seconds: Number(appendSec) || 300
          }
        });
        toast("已保存用户设置与参数");
        onSaved && onSaved();
        onClose();
      } catch (e) {
        toast("保存失败：" + e.message, "error");
      } finally { setSaving(false); }
    };

    return html`
      <div class="scrim" onClick=${onClose}/>
      <aside class="drawer" role="dialog" aria-label="用户设置">
        <header>
          <div>
            <h3>用户设置与参数</h3>
            <p>增删监控 · 分组 · 配色 · 静音 · 语音播报 · 查追加 · 轮询周期</p>
          </div>
          <span class="spacer"/>
          <button class="btn quiet" onClick=${onClose}>关闭</button>
        </header>

        <div class="add-box">
          <h4>+ 添加监控用户</h4>
          <div class="add-form">
            <select class="grp-sel src-sel" value=${addSrc} title="来源" onChange=${e => setAddSrc(e.target.value)}>
              <option value="guba">股吧</option>
              <option value="ths">同花顺</option>
            </select>
            <input class="input-text uid-input" placeholder=${addSrc === "ths" ? "同花顺用户 ID，或粘贴他的帖子/主页链接" : "输入用户数字 UID"} value=${uidInput}
                   onInput=${e => setUidInput(e.target.value)} onKeyDown=${e => e.key === "Enter" && probeUser()}/>
            <button class="btn quiet" disabled=${probing} onClick=${probeUser}>${probing ? "检测中…" : "检测昵称"}</button>
            <input class="input-text name-input" placeholder="备注名（选填）" value=${nameInput}
                   onInput=${e => setNameInput(e.target.value)} onKeyDown=${e => e.key === "Enter" && addUser()}/>
            <button class="btn primary" disabled=${adding} onClick=${addUser}>${adding ? "添加中…" : "确认添加"}</button>
          </div>
        </div>

        <div class="group-box">
          <h4>分组管理 <small>组色是组内用户的默认颜色，用户自己选了颜色则以用户为准</small></h4>
          ${pendGroups.map((g, i) => html`
            <div class="grp-row" key=${i}>
              <div class="grp-ord">
                <button class="btn-mini" title="上移" disabled=${i === 0} onClick=${() => moveGroup(i, -1)}>▲</button>
                <button class="btn-mini" title="下移" disabled=${i === pendGroups.length - 1} onClick=${() => moveGroup(i, 1)}>▼</button>
              </div>
              <input class="uname-edit grp-name" value=${g.name} maxlength="20" title="点击直接改组名"
                     style=${g.color ? { "--uc": g.color } : undefined}
                     onInput=${e => renameGroup(i, e.target.value)}/>
              <span class="grp-n">${Object.values(pend).filter(u => u.group === g.name).length} 人</span>
              <div class="swatches">
                <button class=${"swatch none" + (!g.color ? " on" : "")} title="不设组色" onClick=${() => updGroup(i, { color: null })}>无</button>
                ${PALETTE.map(([nm, hx]) => html`
                  <button key=${hx} class=${"swatch" + ((g.color || "").toLowerCase() === hx.toLowerCase() ? " on" : "")} title=${nm}
                          style=${{ "--c": hx }} onClick=${() => updGroup(i, { color: hx })}/>`)}
              </div>
              <button class="btn-del" title="删除分组" onClick=${() => delGroup(i)}>${I.trash}</button>
            </div>`)}
          <div class="add-form">
            <input class="input-text name-input" placeholder="新分组名" value=${newGroup} maxlength="20"
                   onInput=${e => setNewGroup(e.target.value)} onKeyDown=${e => e.key === "Enter" && addGroup()}/>
            <button class="btn quiet" onClick=${addGroup}>+ 新建分组</button>
            ${!pendGroups.length && html`<span class="hint">还没有分组；建好后在下方给每位用户选择所属分组，侧栏会按组收纳并支持「只看本组」</span>`}
          </div>
        </div>

        <div class="legend">
          ${PALETTE.map(([nm, hx]) => html`<span key=${hx}><i style=${{ "--c": hx }}/>${nm}</span>`)}
        </div>

        <div class="list">
          ${users.map(u => {
            const uidStr = String(u.uid);
            const p = pend[uidStr] || u;
            const gc = groupColorOf(p.group);
            const eff = p.color || gc;
            return html`
              <div class="srow" key=${uidStr} style=${eff ? { "--uc": eff } : undefined}>
                <div class="who">
                  <input class="uname-edit" value=${p.name} title="点击直接修改备注名"
                         onInput=${e => upd(uidStr, { name: e.target.value })}/>
                  <span>${u.source === "ths" && html`<em class="src-tag">同花顺</em>`}${u.uid}</span>
                  <div class="who-sels">
                    ${pendGroups.length > 0 && html`
                      <select class="grp-sel" value=${p.group || ""} title="所属分组"
                              onChange=${e => upd(uidStr, { group: e.target.value || null })}>
                        <option value="">未分组</option>
                        ${pendGroups.map(g => html`<option key=${g.name} value=${g.name}>${g.name}</option>`)}
                      </select>`}
                    <select class="grp-sel snd-sel" value=${p.sound || ""} disabled=${p.mute || p.hidden}
                            title=${p.mute || p.hidden ? "已静音/隐藏，不响" : "该用户的提示音（选中即试听）"}
                            onChange=${e => { const v = e.target.value || null; upd(uidStr, { sound: v }); playSound(v || soundName, soundVol / 100); }}>
                      <option value="">默认音</option>
                      ${SOUNDS.map(([id, nm]) => html`<option key=${id} value=${id}>${nm}</option>`)}
                    </select>
                  </div>
                </div>
                <div class="swatches">
                  <button class=${"swatch none" + (!p.color ? " on" : "")} title=${gc ? "不单独选色，跟随分组的组色" : "默认（按类型配色）"}
                          style=${gc ? { "--c": gc, borderColor: gc, color: gc } : undefined}
                          onClick=${() => upd(uidStr, { color: null })}>${gc ? "组色" : "默认"}</button>
                  ${PALETTE.map(([nm, hx]) => html`
                    <button key=${hx} class=${"swatch" + ((p.color || "").toLowerCase() === hx.toLowerCase() ? " on" : "")} title=${nm}
                            style=${{ "--c": hx }} onClick=${() => upd(uidStr, { color: hx })}/>`)}
                </div>
                <div class="toggles">
                  <label class=${"tg" + (p.mute ? " on" : "")} onClick=${() => upd(uidStr, { mute: !p.mute })}><i/>静音</label>
                  <label class=${"tg" + (p.hidden ? " on" : "")} title="照常抓取入库，但「全部」和分组里不显示、不提醒；侧栏单独点他仍可查看"
                         onClick=${() => upd(uidStr, { hidden: !p.hidden })}><i/>隐藏</label>
                  <label class=${"tg" + (p.tts ? " on" : "") + (p.mute || p.hidden ? " dim" : "")}
                         title=${p.mute || p.hidden ? "已静音/隐藏，不会播报" : "收到该用户新消息时语音播报"}
                         onClick=${() => {
                           const next = !p.tts;
                           upd(uidStr, { tts: next });
                           if (next && !p.mute && !p.hidden) {
                             speakText(`已开启，${p.name || u.name}语音播报`, { volume: soundVol / 100, rate: ttsRate, interrupt: true });
                           }
                         }}><i/>语音播报</label>
                  ${u.check_appends !== null && u.check_appends !== undefined && html`
                    <label class=${"tg" + (p.check_appends ? " on" : "")} onClick=${() => upd(uidStr, { check_appends: !p.check_appends })}><i/>查追加</label>`}
                  <button class="btn-del" title="取消关注该用户" onClick=${() => delUser(u)}>${I.trash}</button>
                </div>
              </div>`;
          })}
          ${!users.length && html`<p class="empty">暂未关注任何用户，请在上方输入 UID 添加。</p>`}
        </div>

        <div class="cfg-box">
          <h4>运行与提醒参数</h4>
          <div class="cfg-row">
            <label>轮询间隔: <input type="number" class="input-text" min="10" max="3600" value=${pollSec} onInput=${e => setPollSec(e.target.value)}/> 秒</label>
            <label>查追加间隔: <input type="number" class="input-text" min="30" max="7200" value=${appendSec} onInput=${e => setAppendSec(e.target.value)}/> 秒</label>
          </div>
          <div class="cfg-row" style=${{ marginTop: "10px", display: "flex", alignItems: "center", justifyContent: "space-between" }}>
            <label style=${{ display: "inline-flex", alignItems: "center", gap: "6px", cursor: "pointer" }}>
              <input type="checkbox" checked=${sound} onChange=${e => onToggleSound && onToggleSound(e.target.checked)}/>
              <span>后台盯盘声音提示</span>
            </label>
            <button class="btn quiet" style=${{ padding: "3px 10px", fontSize: "12px" }} onClick=${() => playSound(soundName, soundVol / 100)}>${I.volume} 试听</button>
          </div>
          <div class="cfg-row snd-row">
            <label>默认音:
              <select class="grp-sel" value=${soundName}
                      onChange=${e => { onSoundName(e.target.value); playSound(e.target.value, soundVol / 100); }}>
                ${SOUNDS.map(([id, nm]) => html`<option key=${id} value=${id}>${nm}</option>`)}
              </select>
            </label>
            <label class="vol">音量:
              <input type="range" min="0" max="100" step="5" value=${soundVol}
                     onInput=${e => onSoundVol(Number(e.target.value))}
                     onChange=${e => playSound(soundName, Number(e.target.value) / 100)}/>
              <b>${soundVol}%</b>
            </label>
            <label class="vol">语速:
              <input type="range" min="0.8" max="1.6" step="0.1" value=${ttsRate}
                     onInput=${e => onTtsRate(Number(e.target.value))}
                     onChange=${e => speakText("语音播报测试", { volume: soundVol / 100, rate: Number(e.target.value), interrupt: true })}/>
              <b>${Number(ttsRate).toFixed(1)}x</b>
            </label>
            <button class="btn quiet" style=${{ padding: "3px 10px", fontSize: "12px" }}
                    onClick=${() => {
                      if (!speakText("语音播报测试，当前语速正常", { volume: soundVol / 100, rate: ttsRate, interrupt: true })) {
                        toast("当前浏览器不支持语音播报或音量为 0", "error");
                      }
                    }}>试听语音</button>
          </div>
          <p class="hint">声音只在页面处于后台或窗口没焦点时响；用户行里可单独指定提示音，「默认音」即跟随上面的设置。默认音和音量只存在本浏览器，每位用户的提示音随「保存设置」写进配置。</p>
        </div>

        <footer>
          <button class="btn" onClick=${onClose}>取消</button>
          <button class="btn primary" disabled=${saving} onClick=${save}>${saving ? "保存中…" : "保存设置"}</button>
        </footer>
      </aside>`;
  }


  /* ---------- AI 日报 ---------- */
  const fmtElapsed = s => s < 60 ? s + "s" : Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0");
  const shiftDate = (d, n) => {
    const t = new Date(d + "T00:00:00"); t.setDate(t.getDate() + n);
    const p = x => String(x).padStart(2, "0");
    return t.getFullYear() + "-" + p(t.getMonth() + 1) + "-" + p(t.getDate());
  };
  // 模型输出的 Markdown 里若夹带 HTML 标签一律转义掉再交给 marked，页面上只认 Markdown 语法
  const renderMd = md => (window.marked ? window.marked.parse((md || "").replace(/</g, "&lt;").replace(/>/g, "&gt;"), { breaks: true }) : "");

  function AiDrawer({ onClose, toast, onSaved }) {
    const [cfg, setCfg] = useState(null);
    const [saving, setSaving] = useState(false);
    const [testing, setTesting] = useState(null);

    useEffect(() => {
      fetch("/api/ai/settings").then(r => r.json()).then(d => {
        setCfg({ active: d.active, prompt: d.prompt || "", defaultPrompt: d.default_prompt || "",
                 profiles: (d.profiles || []).map(p => ({ ...p, api_key: "" })) });
      }).catch(e => toast("读取 AI 设置失败：" + e.message, "error"));
    }, []);
    useEffect(() => {
      const h = e => e.key === "Escape" && onClose();
      window.addEventListener("keydown", h); return () => window.removeEventListener("keydown", h);
    }, [onClose]);

    if (!cfg) return html`<div class="scrim" onClick=${onClose}/><aside class="drawer" role="dialog"><header><h3>AI 设置</h3></header><p class="empty">读取中…</p></aside>`;

    const upd = (i, patch) => setCfg(c => ({ ...c, profiles: c.profiles.map((p, j) => j === i ? { ...p, ...patch } : p) }));
    const add = () => setCfg(c => {
      const id = "p" + Date.now().toString(36);
      return { ...c, active: c.active || id, profiles: [...c.profiles, { id, name: "DeepSeek", base_url: "https://api.deepseek.com", model: "deepseek-flash", thinking: "low", api_key: "", key_hint: "", has_key: false }] };
    });
    const del = i => setCfg(c => {
      const profiles = c.profiles.filter((_, j) => j !== i);
      const active = profiles.some(p => p.id === c.active) ? c.active : (profiles[0] ? profiles[0].id : "");
      return { ...c, profiles, active };
    });
    const test = async (p) => {
      setTesting(p.id);
      try {
        const d = await post("/api/ai/test", { profile: p });
        toast("连通：" + (d.reply || "").slice(0, 30));
      } catch (e) { toast("测试失败：" + e.message, "error"); }
      finally { setTesting(null); }
    };
    const save = async () => {
      setSaving(true);
      try {
        await post("/api/ai/settings", { active: cfg.active, prompt: cfg.prompt, profiles: cfg.profiles.map(p => ({ id: p.id, name: p.name, base_url: p.base_url, model: p.model, thinking: p.thinking || "", api_key: p.api_key || undefined })) });
        toast("AI 设置已保存");
        onSaved && onSaved();
        onClose();
      } catch (e) { toast("保存失败：" + e.message, "error"); }
      finally { setSaving(false); }
    };

    return html`
      <div class="scrim" onClick=${onClose}/>
      <aside class="drawer" role="dialog" aria-label="AI 设置">
        <header>
          <div>
            <h3>AI 设置</h3>
            <p>OpenAI 兼容接口都能用：DeepSeek / 千问 / Kimi / OpenAI …；Key 只存在本机 config.json</p>
          </div>
          <span class="spacer"/>
          <button class="btn quiet" onClick=${onClose}>关闭</button>
        </header>
        <div class="list" style=${{ padding: "12px 0 8px" }}>
          ${cfg.profiles.map((p, i) => html`
            <div key=${p.id} class=${"ai-prof" + (cfg.active === p.id ? " on" : "")}>
              <div class="head">
                <label class="radio"><input type="radio" name="ai-active" checked=${cfg.active === p.id} onChange=${() => setCfg(c => ({ ...c, active: p.id }))}/>使用这个</label>
                <input class="input-text" style=${{ width: "140px" }} placeholder="名称" value=${p.name} onInput=${e => upd(i, { name: e.target.value })}/>
                <span class="spacer"/>
                ${p.has_key && !p.api_key && html`<span class="hint">Key ${p.key_hint}</span>`}
              </div>
              <div class="row"><label>接口地址</label><input class="input-text mono" placeholder="https://api.deepseek.com" value=${p.base_url} onInput=${e => upd(i, { base_url: e.target.value })}/></div>
              <div class="row"><label>模型</label><input class="input-text mono" placeholder="deepseek-flash" value=${p.model} onInput=${e => upd(i, { model: e.target.value })}/></div>
              <div class="row"><label>思考模式</label>
                <select class="input-text" value=${p.thinking || ""} onChange=${e => upd(i, { thinking: e.target.value })}>
                  <option value="">模型默认（DeepSeek 为开·高）</option>
                  <option value="off">关闭</option>
                  <option value="low">开·低（推荐，整理归纳够用）</option>
                  <option value="high">开·高</option>
                  <option value="max">开·最大</option>
                </select>
                <span class="hint">仅 DeepSeek 认这个参数；其它厂商请选「模型默认」</span>
              </div>
              <div class="row"><label>API Key</label><input class="input-text mono" type="password" autocomplete="off" placeholder=${p.has_key ? "留空则不改" : "sk-…"} value=${p.api_key} onInput=${e => upd(i, { api_key: e.target.value })}/></div>
              <div class="ops">
                <button class="btn quiet" disabled=${testing === p.id} onClick=${() => test(p)}>${testing === p.id ? "测试中…" : "测试连接"}</button>
                <button class="btn quiet" onClick=${() => del(i)}>删除</button>
              </div>
            </div>`)}
          <div style=${{ padding: "0 24px 8px" }}><button class="btn" onClick=${add}>+ 添加接口配置</button></div>
          <div class="ai-prompt">
            <h4>总结要求（可改）</h4>
            <p>留空用默认。博主/日期/条数和当天的原始动态由程序自动拼在这段后面。</p>
            <textarea placeholder=${cfg.defaultPrompt} value=${cfg.prompt} onInput=${e => setCfg(c => ({ ...c, prompt: e.target.value }))}/>
            ${cfg.prompt && html`<button class="btn quiet" style=${{ marginTop: "6px" }} onClick=${() => setCfg(c => ({ ...c, prompt: "" }))}>恢复默认</button>`}
          </div>
        </div>
        <footer>
          <button class="btn" onClick=${onClose}>取消</button>
          <button class="btn primary" disabled=${saving} onClick=${save}>${saving ? "保存中…" : "保存"}</button>
        </footer>
      </aside>`;
  }

  function SummaryView({ users, initialUser, toast, onOpenAi, aiVersion }) {
    const [who, setWho] = useState(() => initialUser || (users[0] && users[0].name) || "");
    const [date, setDate] = useState(today);
    const [rec, setRec] = useState(null);         // 缓存的/刚生成的日报
    const [count, setCount] = useState(null);     // 当天当前有效条数
    const [done, setDone] = useState(() => new Set());   // 当天已经生成过日报的博主
    // 生成中的任务按「博主|日期」记开始时间：切到别人/别的日期时按钮和等待提示跟着换，原来那个照常在后台跑完
    const [pending, setPending] = useState({});
    const [now, setNow] = useState(Date.now);     // 生成中已等待秒数：思考模式下跑几分钟很正常，得让人看出没卡死
    const [err, setErr] = useState("");
    const seq = useRef(0);
    const viewKey = who + "|" + date;
    const viewRef = useRef(viewKey);
    viewRef.current = viewKey;
    const busy = !!pending[viewKey];
    const elapsed = busy ? Math.max(0, Math.floor((now - pending[viewKey]) / 1000)) : 0;
    const anyPending = Object.keys(pending).length > 0;

    useEffect(() => {
      if (!anyPending) return;
      setNow(Date.now());
      const id = setInterval(() => setNow(Date.now()), 1000);
      return () => clearInterval(id);
    }, [anyPending]);

    useEffect(() => { if (!who && users[0]) setWho(users[0].name); }, [users]);

    // 切人/切日期：先看有没有缓存
    useEffect(() => {
      if (!who) return;
      const my = ++seq.current;
      setRec(null); setCount(null); setErr("");
      fetch("/api/ai/summary?name=" + encodeURIComponent(who) + "&date=" + date).then(r => r.json()).then(d => {
        if (my !== seq.current) return;
        if (!d.ok) throw new Error(d.error || "读取失败");
        setRec(d.summary || null); setCount(d.current_count); setDone(new Set(d.done || []));
      }).catch(e => my === seq.current && setErr(e.message));
    }, [who, date, aiVersion]);

    const gen = async (force) => {
      if (!who || pending[viewKey]) return;
      const name = who, day = date, key = viewKey;
      setPending(p => ({ ...p, [key]: Date.now() }));
      setErr("");
      try {
        const d = await post("/api/ai/summary", { name, date: day, force: !!force });
        if (viewRef.current === key) {
          ++seq.current;   // 作废这期间切回来时发出的缓存查询，免得它晚到把刚生成的盖掉
          setRec(d.summary);
          setCount(d.summary.item_count);
        }
        if (viewRef.current.endsWith("|" + day)) setDone(prev => new Set([...prev, name]));
        if (!d.cached) toast(viewRef.current === key ? "日报已生成" : `${name} ${day} 的日报已生成`);
      } catch (e) {
        if (viewRef.current === key) setErr(e.message);
        else toast(`${name} ${day} 的日报生成失败：${e.message}`, "error");
      } finally {
        setPending(p => { const n = { ...p }; delete n[key]; return n; });
      }
    };

    const stale = rec && count !== null && count > (rec.item_count || 0);
    return html`
      <div class="sum">
        <div class="sum-bar">
          <div class="who">
            ${users.map(u => html`
              <button key=${u.uid} class=${"chip" + (who === u.name ? " on" : "") + (done.has(u.name) ? " done" : "")} style=${u.color ? { "--uc": u.color } : undefined}
                      title=${done.has(u.name) ? u.name + "：这天已生成过日报" : u.name} onClick=${() => setWho(u.name)}><i/><span>${u.name}</span>${done.has(u.name) && I.check}</button>`)}
          </div>
          <span class="spacer"/>
          <div class="date">
            <button class="btn quiet" title="前一天" onClick=${() => setDate(d => shiftDate(d, -1))}>${I.left}</button>
            <input type="date" value=${date} max=${today()} onInput=${e => e.target.value && setDate(e.target.value)}/>
            <button class="btn quiet" title="后一天" disabled=${date >= today()} onClick=${() => setDate(d => shiftDate(d, 1))}>${I.right}</button>
          </div>
          <button class="btn primary" disabled=${busy || !who || count === 0} onClick=${() => gen(!!rec)}>
            ${I.spark}<span class="lbl">${busy ? "生成中 " + fmtElapsed(elapsed) : rec ? "重新生成" : "生成日报"}</span>
          </button>
          <button class="btn quiet" title="AI 接口与提示词设置" onClick=${onOpenAi}>${I.gear}</button>
        </div>

        <div class="sum-meta">
          <span>当天有效动态 <b>${count === null ? "…" : count}</b> 条</span>
          ${rec && html`<span>生成于 <b>${rec.created_at}</b></span><span>模型 <b>${rec.model || "—"}</b></span><span>基于 <b>${rec.item_count}</b> 条</span>`}
          ${stale && html`<span class="warn">生成后又抓到 ${count - rec.item_count} 条新动态，可点「重新生成」</span>`}
        </div>

        ${busy && html`<div class="sum-wait"><i/><span>正在让模型读 ${count || ""} 条动态，通常 20~60 秒…</span></div>`}
        ${!busy && err && html`<div class="sum-err">${err}</div>`}
        ${!busy && !err && rec && html`<div class="sum-body" dangerouslySetInnerHTML=${{ __html: renderMd(rec.text) }}/>`}
        ${!busy && !err && !rec && count !== null && html`
          <p class="empty">${count === 0 ? `${who} 在 ${date} 没有可总结的动态。` : `还没有生成过 ${who} 在 ${date} 的日报，点右上角「生成日报」。`}</p>`}
        ${!users.length && html`<p class="empty">还没有监控用户。</p>`}
      </div>`;
  }


  /* ---------- 我的评论 ----------
   * 自己账号的全部历史评论：后端点「同步」时翻 myreply 接口存进 my_replies 表，这里只读本地库。
   * 按时间倒序（最新在上，跟翻历史的习惯一致，和动态列表相反）；同步进度走 SSE 的 my_sync 事件。 */
  const MY_PAGE = 50;
  // 粘贴整个主页地址也认：https://i.eastmoney.com/1234567890123456 → 取里面最长的一串数字
  const pickUid = v => { const m = String(v || "").match(/\d{6,}/g); return m ? m.sort((a, b) => b.length - a.length)[0] : String(v || "").trim(); };

  function MyReplyCard({ it, kw, onTarget, stockDict, stockRegex }) {
    const target = it.to_user || it.post_user;
    return html`
      <article class="mcard">
        <div class="mhead">
          ${it.to_user
            ? html`<span class="mto">回复 <button class="tuser" title=${"只看回复 " + it.to_user + " 的"} onClick=${() => onTarget(it.to_user)}>@${highlight(it.to_user, kw)}</button></span>`
            : html`<span class="mto">评论${target ? html` <button class="tuser" title=${"只看回复 " + target + " 的"} onClick=${() => onTarget(target)}>@${highlight(target, kw)}</button> 的帖子` : "帖子"}</span>`}
          ${it.bar && html`<span class="bar">${highlight(it.bar, kw)}</span>`}
          <time class="t" dateTime=${it.time} title=${it.time}>${it.time.slice(11, 16)}</time>
        </div>
        ${it.to_text && html`
          <blockquote class="quote" title="被回复的评论"><span class="qwho">${it.to_user}：</span>${renderRichContent(it.to_text, kw, stockDict, stockRegex)}</blockquote>`}
        <div class="mtxt">${renderRichContent(it.content || "(无正文)", kw, stockDict, stockRegex)}</div>
        <div class="mfoot">
          ${it.post_title && html`<span class="ptitle" title=${it.post_title}>《${highlight(it.post_title, kw)}》</span>`}
          ${it.to_user && it.post_user && html`<span>帖主 ${highlight(it.post_user, kw)}</span>`}
          ${it.link && html`<a href=${it.link} target="_blank" rel="noopener">打开原帖 ↗</a>`}
        </div>
      </article>`;
  }

  function MineView({ syncEvent, toast, stockDict, stockRegex }) {
    const [data, setData] = useState(null);       // 第一页响应里的 uid / total / targets / range / meta
    const [items, setItems] = useState([]);
    const [hasMore, setHasMore] = useState(false);
    const [sync, setSync] = useState(null);
    const [query, setQuery] = useState("");
    const [q, setQ] = useState("");               // 防抖后的关键词
    const [to, setTo] = useState("");
    const [moreBusy, setMoreBusy] = useState(false);
    const [uidInput, setUidInput] = useState("");
    const [editUid, setEditUid] = useState(false);
    const [allTargets, setAllTargets] = useState(false);
    const seq = useRef(0);
    const gotEvent = useRef(false);   // 收到过 SSE 进度就以它为准，别被一个晚到的 GET 响应里的旧状态盖掉

    const load = useCallback(async (cursor) => {
      const my = ++seq.current;
      const p = new URLSearchParams({ limit: String(MY_PAGE) });
      if (q) p.set("q", q);
      if (to) p.set("to", to);
      if (cursor) { p.set("before", cursor.time); p.set("before_key", cursor.key); }
      const r = await fetch("/api/my/replies?" + p, { cache: "no-store" });
      const d = await r.json();
      if (my !== seq.current) return;
      if (!d.ok) throw new Error(d.error || "读取失败");
      if (!gotEvent.current) setSync(d.sync);
      setHasMore(!!d.has_more);
      if (cursor) setItems(prev => prev.concat(d.items || []));
      else { setItems(d.items || []); setData(d); }
    }, [q, to]);

    useEffect(() => { const t = setTimeout(() => setQ(query.trim()), 300); return () => clearTimeout(t); }, [query]);
    useEffect(() => { load().catch(e => toast("读取失败：" + e.message, "error")); }, [load]);
    // 同步进度：每翻完一页刷新一次第一页（本地库，很便宜），跑完再刷一次拿最终的总数和对象排行
    const lastPage = useRef(-1);
    useEffect(() => {
      if (!syncEvent) return;
      gotEvent.current = true;
      setSync(syncEvent);
      if (!syncEvent.running || syncEvent.page !== lastPage.current) {
        lastPage.current = syncEvent.page;
        if (!syncEvent.running || items.length <= MY_PAGE) load().catch(() => {});
      }
    }, [syncEvent]);

    const startSync = async (opts) => {
      try {
        const d = await post("/api/my/sync", opts || {});
        setSync(d.sync);
        if (opts && opts.uid) { setEditUid(false); setTo(""); setQuery(""); load().catch(() => {}); }
      } catch (e) { toast(e.message, "error"); }
    };
    const submitUid = () => {
      const uid = pickUid(uidInput);
      if (!/^\d+$/.test(uid)) return toast("UID 是一串纯数字，个人主页地址 i.eastmoney.com/ 后面那段", "error");
      startSync({ uid });
    };
    const loadMore = async () => {
      const last = items[items.length - 1];
      if (!last || moreBusy) return;
      setMoreBusy(true);
      try { await load(last); } catch (e) { toast("加载失败：" + e.message, "error"); }
      finally { setMoreBusy(false); }
    };

    if (!data) return html`<div class="mine"><p class="empty">读取中…</p></div>`;
    const running = !!(sync && sync.running);
    const meta = data.meta || {};

    if (!data.uid || editUid) return html`
      <div class="mine">
        <div class="mine-setup">
          <h3>${data.uid ? "更换自己的 UID" : "先告诉谛听你是谁"}</h3>
          <p>打开自己的东方财富个人主页，地址 <code>i.eastmoney.com/</code> 后面那串数字就是 UID（直接粘贴整个地址也行）。</p>
          <div class="add-form">
            <input class="input-text uid-input" placeholder="你的 UID" value=${uidInput} autoFocus
                   onInput=${e => setUidInput(e.target.value)} onKeyDown=${e => e.key === "Enter" && submitUid()}/>
            <button class="btn primary" disabled=${running} onClick=${submitUid}>保存并开始同步</button>
            ${data.uid && html`<button class="btn quiet" onClick=${() => setEditUid(false)}>取消</button>`}
          </div>
          <p class="hint">评论列表是公开接口，按页往回翻、每页间隔两秒左右，几千条要翻几分钟；同步在后台进行，可以切回动态列表。
            之后再点「同步最新」只补新增的部分。数据只存在本机 messages.db 里。</p>
        </div>
      </div>`;

    // 按日期分组（倒序）
    const groups = [];
    for (const it of items) {
      const d = it.time.slice(0, 10);
      if (!groups.length || groups[groups.length - 1][0] !== d) groups.push([d, []]);
      groups[groups.length - 1][1].push(it);
    }
    const targets = data.targets || [];
    const shownTargets = allTargets ? targets : targets.slice(0, 12);
    const filtering = !!(q || to);
    return html`
      <div class="mine">
        <div class="mine-head">
          <div class="who">
            <h2>我的评论</h2>
            ${meta.nickname && html`<span class="nick">${meta.nickname}</span>`}
            <button class="uid" title="更换 UID" onClick=${() => { setUidInput(data.uid); setEditUid(true); }}>UID ${data.uid}</button>
          </div>
          <span class="spacer"/>
          ${running
            ? html`<button class="btn" onClick=${() => post("/api/my/sync", { cancel: true }).catch(e => toast(e.message, "error"))}>${I.pause}<span class="lbl">停止同步</span></button>`
            : html`
              <button class="btn quiet" title="从第 1 页重新翻到最后一页（补漏用，比较慢）"
                      onClick=${() => window.confirm("从第 1 页重新翻一遍全部评论？评论多的话要好几分钟。") && startSync({ full: true })}>全量重翻</button>
              <button class="btn primary" onClick=${() => startSync()}>${I.down}<span class="lbl">${data.total ? "同步最新" : "开始同步"}</span></button>`}
        </div>

        <div class="sum-meta">
          <span>共 <b>${(data.total || 0).toLocaleString()}</b> 条</span>
          ${data.range && data.range[0] && html`<span>最早 <b>${data.range[0].slice(0, 10)}</b></span>`}
          ${meta.last_sync && html`<span>上次同步 <b>${meta.last_sync.slice(5, 16)}</b></span>`}
          ${data.total > 0 && !meta.complete && !running && html`<span class="warn">还没翻到最早的评论，再点一次同步会接着翻</span>`}
        </div>
        ${sync && sync.text && html`
          <div class=${"mine-sync" + (sync.error ? " err" : "") + (running ? " on" : "")}>${running && html`<i/>`}<span>${sync.text}</span></div>`}

        <div class="mine-filter">
          <div class="search-wrap">
            <span class="search-icon">${I.search}</span>
            <input class="search-input" placeholder="搜评论、帖子标题、对方原话…" value=${query} onInput=${e => setQuery(e.target.value)}
                   onKeyDown=${e => e.key === "Escape" && setQuery("")}/>
            ${query && html`<button class="search-clear" title="清空" onClick=${() => setQuery("")}>${I.x}</button>`}
          </div>
          ${targets.length > 0 && html`
            <div class="targets">
              <span class="tl">回复对象</span>
              <button class=${"chip" + (!to ? " on" : "")} onClick=${() => setTo("")}><span>全部</span></button>
              ${to && !shownTargets.some(t => t.name === to) && html`<button class="chip on"><span>${to}</span></button>`}
              ${shownTargets.map(t => html`
                <button key=${t.name} class=${"chip" + (to === t.name ? " on" : "")} title=${"回复过 " + t.name + " " + t.count + " 次"}
                        onClick=${() => setTo(v => v === t.name ? "" : t.name)}><span>${t.name}</span><em>${t.count}</em></button>`)}
              ${targets.length > 12 && html`<button class="link" onClick=${() => setAllTargets(v => !v)}>${allTargets ? "收起" : "更多 " + (targets.length - 12)}</button>`}
            </div>`}
        </div>
        ${filtering && html`<div class="sum-meta"><span>筛选出 <b>${(data.matched || 0).toLocaleString()}</b> 条</span>
          <button class="link" onClick=${() => { setQuery(""); setTo(""); }}>清除筛选</button></div>`}

        ${groups.map(([d, list]) => html`
          <section key=${d}>
            <div class="dhead"><span class="d">${d === today() ? "今天" : d}</span><span class="wk">${weekday(d)}</span>
              <span class="n">${list.length}</span><span class="rule"/></div>
            <div class="cards">
              ${list.map(it => html`<${MyReplyCard} key=${it.key} it=${it} kw=${q} onTarget=${n => setTo(n)} stockDict=${stockDict} stockRegex=${stockRegex}/>`)}
            </div>
          </section>`)}
        ${hasMore && html`<div class="older"><button class="btn quiet" disabled=${moreBusy} onClick=${loadMore}>${moreBusy ? "加载中…" : "加载更多"}</button></div>`}
        ${!items.length && html`<p class="empty">${filtering ? "没有符合条件的评论。" : running ? "正在同步，翻完第一页就会显示…" : "本地还没有评论，点右上角「开始同步」。"}</p>`}
      </div>`;
  }


  /* ---------- 大盘条 ---------- */
  const PHASE = {
    pre: { cls: "pre", lbl: "集合竞价" }, open: { cls: "", lbl: "盘中" }, lunch: { cls: "off", lbl: "午间休市" },
    closed: { cls: "off", lbl: "已收盘" }, holiday: { cls: "off", lbl: "休市" },
  };
  const fmtPct = p => (p > 0 ? "+" : "") + p.toFixed(2) + "%";
  // 成交额：≥1 万亿显示两位小数的万亿，否则取整到亿
  const fmtAmt = yuan => yuan >= 1e12
    ? html`${(yuan / 1e12).toFixed(2)}<span class="unit">万亿</span>`
    : html`${Math.round(yuan / 1e8)}<span class="unit">亿</span>`;
  // 较昨日的成交额差：整数亿，带符号；≥1 万亿也按亿显示（"+12345亿"），跟东财首页一致
  const fmtDiff = yuan => (yuan > 0 ? "+" : yuan < 0 ? "−" : "") + Math.round(Math.abs(yuan) / 1e8) + "亿";
  // 北京时间时钟（到秒）：单独一个组件每秒只重画自己，不带着整条大盘条重渲染。
  // 用 Intl 指定 Asia/Shanghai，电脑时区不是东八区也照样显示北京时间。
  const BJ_FMT = new Intl.DateTimeFormat("zh-CN", { timeZone: "Asia/Shanghai", hour12: false, hour: "2-digit", minute: "2-digit", second: "2-digit" });
  function BeijingClock({ title }) {
    const [now, setNow] = useState(() => new Date());
    useEffect(() => {
      let t;
      // 对齐到整秒再跳，避免和系统时钟差半秒
      const tick = () => { setNow(new Date()); t = setTimeout(tick, 1000 - (Date.now() % 1000) + 5); };
      t = setTimeout(tick, 1000 - (Date.now() % 1000) + 5);
      return () => clearTimeout(t);
    }, []);
    return html`<time class="clock" title=${title}>${BJ_FMT.format(now)}</time>`;
  }

  // KOSPI 迷你分时：横轴固定为全天（北京 8:00~14:30），线随时间从左往右长；虚线是昨收。
  // viewBox 宽 = 桶数，preserveAspectRatio="none" 让它随可用宽度伸缩，线宽靠 non-scaling-stroke 保持 1px 多。
  function Spark({ k }) {
    const line = k.line, n = k.slots || line.length, H = 20, pad = 2;
    let lo = Math.min(k.prev, ...line), hi = Math.max(k.prev, ...line);
    if (hi - lo < 1e-6) { hi += 1; lo -= 1; }
    const y = v => (pad + (hi - v) / (hi - lo) * (H - 2 * pad)).toFixed(2);
    const pts = line.map((v, i) => i + "," + y(v)).join(" ");
    const last = line[line.length - 1];
    const cls = last > k.prev ? "up" : last < k.prev ? "dn" : "flat";
    return html`<svg class=${"spark " + cls} viewBox=${"0 0 " + (n - 1) + " " + H} preserveAspectRatio="none" aria-hidden="true">
      <line class="base" x1="0" x2=${n - 1} y1=${y(k.prev)} y2=${y(k.prev)}/>
      <polyline points=${pts}/>
    </svg>`;
  }

  function MarketStrip({ data, onHide }) {
    if (!data) return html`<div class="mkt"><span class="seg"><span class="muted">大盘数据加载中…</span></span></div>`;
    const ph = PHASE[data.phase] || PHASE.closed;
    const stale = data.phase === "closed" || data.phase === "holiday" || !!data.err;
    const vol = data.vol;
    // 迷你双柱：今日 vs 昨日同时段，长的那根撑满，另一根按比例
    let w1 = 100, w2 = 100;
    if (vol) { const a = Math.max(0, 1 + vol.ratio); if (a >= 1) w2 = 100 / a; else w1 = a * 100; }
    return html`
      <div class=${"mkt" + (stale ? " stale" : "")} title=${data.trade_date ? "交易日 " + data.trade_date : undefined}>
        <span class="seg"><span class="phase"><span class=${"dot " + ph.cls}/><span class="ph-lbl">${ph.lbl}</span></span></span>
        <span class="seg">
          ${data.idx.map((o, i) => html`<span key=${o.code} class=${"idx " + (o.chg > 0 ? "up" : o.chg < 0 ? "dn" : "flat") + (i >= 3 ? " extra" : i === 2 ? " third" : "")}>
            <span class="nm">${o.nm}</span><span class="px">${o.px.toFixed(2)}</span><span class="chg">${fmtPct(o.chg)}</span></span>`)}
        </span>
        ${data.amt > 0 && html`<span class="seg amt"><span class="lb">两市</span><span class="v">${fmtAmt(data.amt)}</span></span>`}
        ${vol ? html`
          <span class="seg vol" title=${"两市成交额 " + vol.vs + "：" + (vol.diff != null ? fmtDiff(vol.diff) + "（" + fmtPct(vol.ratio * 100) + "）" : fmtPct(vol.ratio * 100))}>
            ${vol.tag === "more" && html`<span class="tag more">▲ 放量</span>`}
            ${vol.tag === "less" && html`<span class="tag less">▼ 缩量</span>`}
            <span class="d">${vol.diff != null ? fmtDiff(vol.diff) : fmtPct(vol.ratio * 100)}</span>
            ${vol.diff != null && html`<span class="pct">${fmtPct(vol.ratio * 100)}</span>`}
            <span class="vs">${vol.vs}</span>
            <span class="bars"><i class="today" style=${{ width: w1 + "%" }}/><i style=${{ width: w2 + "%" }}/></span>
          </span>` : data.phase === "pre" ? html`<span class="seg vol"><span class="muted">开盘后开始比较成交量</span></span>` : null}
        ${data.kospi && html`
          <span class=${"seg kospi" + (data.kospi.open ? "" : " closed")} title=${"韩国 KOSPI（首尔综合指数）" + (data.kospi.open ? "，交易中" : "，已休市")}>
            <span class=${"idx " + (data.kospi.chg > 0 ? "up" : data.kospi.chg < 0 ? "dn" : "flat")}>
              <span class="nm"><span class="lg">KOSPI</span><span class="sm">韩</span></span><span class="px">${data.kospi.px.toFixed(2)}</span><span class="chg">${fmtPct(data.kospi.chg)}</span></span>
            ${data.kospi.line && data.kospi.line.length > 1 && html`<${Spark} k=${data.kospi}/>`}
          </span>`}
        ${data.err && html`<span class="seg"><span class="err" title=${data.err}>${data.err}</span></span>`}
        <span class="seg grow"/>
        <span class="seg tail">
          <${BeijingClock} title=${"北京时间 · 行情 " + data.at + " 刷新"}/>
          <button class="xbtn" title="收起大盘条（顶栏图表按钮或「⋯」菜单可恢复）" onClick=${onHide}>${I.x}</button>
        </span>
      </div>`;
  }

  function App() {
    const [s, dispatch] = useReducer(reducer, initial);
    const [drawer, setDrawer] = useState(false);
    const [aiDrawer, setAiDrawer] = useState(false);
    const [aiVersion, setAiVersion] = useState(0);
    const [view, setView] = useState(() => { const v = store.get("diting.view"); return v === "summary" || v === "mine" ? v : "feed"; });
    // 顶栏「日报」「我的」按钮：点当前所在的视图就回到动态列表
    const switchView = target => setView(v => { const n = v === target ? "feed" : target; store.set("diting.view", n); return n; });
    const viewRef = useRef(view); viewRef.current = view;
    const [mySync, setMySync] = useState(null);   // 「我的评论」同步进度（SSE my_sync 事件）
    const [menu, setMenu] = useState(false);
    const [theme, setTheme] = useState(() => { const t = store.get("diting.theme", "system"); return THEMES.includes(t) ? t : "system"; });
    useEffect(() => { applyTheme(theme); store.set("diting.theme", theme); }, [theme]);
    // 点一下在浅/深之间切；当前跟随系统时按"看起来是什么"取反
    const toggleTheme = () => setTheme(t => (isDarkNow(t) ? "light" : "dark"));
    const [olderBusy, setOlderBusy] = useState(false);
    const prependRef = useRef(null);   // 「加载更早」插入前记下滚动高度，渲染后把视口钉在原处
    const [msg, setMsg] = useState(null);
    // 配图灯箱：{ images: [url...], index }，null 表示没开
    const [lightbox, setLightbox] = useState(null);
    const openImage = useCallback((images, index) => setLightbox({ images, index }), []);
    const toastTimer = useRef(null);
    const toast = useCallback((text, kind) => {
      setMsg({ text, kind });
      clearTimeout(toastTimer.current);
      toastTimer.current = setTimeout(() => setMsg(null), 2600);
    }, []);
    // 点页面任意处收起 ⋯ 菜单
    useEffect(() => {
      if (!menu) return;
      const h = () => setMenu(false);
      window.addEventListener("click", h); return () => window.removeEventListener("click", h);
    }, [menu]);
    const control = useCallback(async (action, okText) => {
      try {
        await post("/api/control", { action });
        if (action === "quit") dispatch({ type: "quit" });
        else if (okText) toast(okText);
      } catch (e) { toast("操作失败：" + e.message, "error"); }
    }, [toast]);
    const act = {
      toggleRun: () => control(s.status.running ? "stop" : "start"),
      test: () => control("test_toast", "已发送测试通知，看右下角"),
      clear: () => window.confirm("清空当前列表？（不会删除 messages.db 里的历史）") && control("clear", "已清空"),
      quit: () => window.confirm("退出谛听？监控会停止，需要重新运行 server.py 才能恢复。") && control("quit"),
    };
    const loadOlder = useCallback(async () => {
      if (olderBusy || !s.hasMore) return;
      const first = s.items[0];
      setOlderBusy(true);
      try {
        const q = first ? "before=" + encodeURIComponent(first.time) + "&before_key=" + encodeURIComponent(first.key)
                        : "before=" + encodeURIComponent("9999-99-99 99:99:99");
        const r = await fetch("/api/items?" + q + "&limit=200", { cache: "no-store" });
        if (!r.ok) throw new Error("HTTP " + r.status);
        const d = await r.json();
        const el = mainRef.current;
        prependRef.current = el ? { h: el.scrollHeight, top: el.scrollTop } : null;
        dispatch({ type: "older", items: d.items || [], hasMore: !!d.has_more });
        if (!(d.items || []).length) toast("没有更早的记录了");
      } catch (e) {
        toast("加载失败：" + e.message, "error");
      } finally { setOlderBusy(false); }
    }, [olderBusy, s.hasMore, s.items, toast]);
    // 滚到顶部附近自动翻页。用 scroll 事件而不是 IntersectionObserver：后台标签页不渲染时 IO 不触发
    const loadOlderRef = useRef(loadOlder); loadOlderRef.current = loadOlder;
    const [rail, setRail] = useState(() => {
      const v = store.get("diting.rail", null);
      return v === null ? window.innerWidth < 900 : !!v;
    });
    const [dense, setDense] = useState(() => store.get("diting.dense", false));
    useEffect(() => store.set("diting.dense", dense), [dense]);
    const [showMarket, setShowMarket] = useState(() => store.get("diting.market", true));
    useEffect(() => store.set("diting.market", showMarket), [showMarket]);
    const toggleDense = () => setDense(d => !d);

    // 全屏：平板/手机浏览器地址栏收不掉，用 Fullscreen API 兜底。iPad Safari 只认 webkit 前缀，
    // 已经是「添加到主屏幕」独立窗口（standalone）时没有地址栏、也没这个 API，按钮不显示。
    const fsDoc = document;
    const fsSupported = !!(fsDoc.fullscreenEnabled || fsDoc.webkitFullscreenEnabled);
    const isFs = () => !!(fsDoc.fullscreenElement || fsDoc.webkitFullscreenElement);
    const [fs, setFs] = useState(isFs);
    useEffect(() => {
      const on = () => setFs(isFs());
      fsDoc.addEventListener("fullscreenchange", on);
      fsDoc.addEventListener("webkitfullscreenchange", on);
      return () => { fsDoc.removeEventListener("fullscreenchange", on); fsDoc.removeEventListener("webkitfullscreenchange", on); };
    }, []);
    const toggleFs = () => {
      const fail = () => toast("浏览器不允许网页全屏，试试「添加到主屏幕」", "error");
      try {
        // 标准 API 返回 Promise、被拒绝时 reject；webkit 前缀版同步执行，没返回值
        const p = isFs()
          ? (fsDoc.exitFullscreen || fsDoc.webkitExitFullscreen).call(fsDoc)
          : (el => (el.requestFullscreen || el.webkitRequestFullscreen).call(el))(fsDoc.documentElement);
        if (p && p.catch) p.catch(fail);
      } catch (e) { fail(); }
    };

    const [sound, setSound] = useState(() => store.get("diting.sound", true));
    useEffect(() => store.set("diting.sound", sound), [sound]);
    const updateSound = on => { if (!on) stopSpeech(); setSound(on); };
    const toggleSound = () => setSound(s => { if (s) stopSpeech(); return !s; });
    const soundRef = useRef(sound); soundRef.current = sound;
    const [soundName, setSoundName] = useState(() => { const v = store.get("diting.soundName", "ding"); return SOUND_IDS.includes(v) ? v : "ding"; });
    useEffect(() => store.set("diting.soundName", soundName), [soundName]);
    const [soundVol, setSoundVol] = useState(() => { const v = Number(store.get("diting.soundVol", 80)); return v >= 0 && v <= 100 ? v : 80; });
    useEffect(() => store.set("diting.soundVol", soundVol), [soundVol]);
    const [ttsRate, setTtsRate] = useState(() => { const v = Number(store.get("diting.ttsRate", 1.0)); return v >= 0.8 && v <= 1.6 ? v : 1.0; });
    useEffect(() => store.set("diting.ttsRate", ttsRate), [ttsRate]);
    const soundPrefRef = useRef(null); soundPrefRef.current = { name: soundName, vol: soundVol, ttsRate };
    const usersRef = useRef(s.users); usersRef.current = s.users;

    const lastSeenKeyRef = useRef(null);
    const leaveTimeRef = useRef(null);
    const [firstUnreadKey, setFirstUnreadKey] = useState(null);
    const [dividerTime, setDividerTime] = useState(null);

    // 监听页面可见性：切走时记录最新条目的 key；切回时若有新动态，标记未读断点
    useEffect(() => {
      const onVisibility = () => {
        if (document.visibilityState === "hidden") {
          const latest = s.items[s.items.length - 1];
          if (latest) {
            lastSeenKeyRef.current = latest.key;
            leaveTimeRef.current = new Date().toTimeString().slice(0, 5);
          }
        } else if (document.visibilityState === "visible") {
          setUnread(0);
          if (lastSeenKeyRef.current && s.items.length > 0) {
            const idx = s.items.findIndex(i => i.key === lastSeenKeyRef.current);
            if (idx !== -1 && idx < s.items.length - 1) {
              setFirstUnreadKey(s.items[idx + 1].key);
              setDividerTime(leaveTimeRef.current || new Date().toTimeString().slice(0, 5));
            }
          }
          const latest = s.items[s.items.length - 1];
          if (latest) lastSeenKeyRef.current = latest.key;
        }
      };
      document.addEventListener("visibilitychange", onVisibility);
      return () => document.removeEventListener("visibilitychange", onVisibility);
    }, [s.items]);

    useEffect(() => {
      if (document.visibilityState === "visible" && s.items.length > 0 && !firstUnreadKey) {
        lastSeenKeyRef.current = s.items[s.items.length - 1].key;
      }
    }, [s.items, firstUnreadKey]);

    const [query, setQuery] = useState("");
    const [searchDb, setSearchDb] = useState(null);
    const [searchBusy, setSearchBusy] = useState(false);
    const searchInputRef = useRef(null);

    useEffect(() => {
      const h = e => {
        if (e.key === "/" && document.activeElement && !["INPUT", "TEXTAREA"].includes(document.activeElement.tagName)) {
          e.preventDefault();
          searchInputRef.current && searchInputRef.current.focus();
        }
      };
      window.addEventListener("keydown", h);
      return () => window.removeEventListener("keydown", h);
    }, []);

    const doDbSearch = async () => {
      const q = query.trim();
      if (!q) return;
      setSearchBusy(true);
      try {
        const r = await fetch("/api/search?q=" + encodeURIComponent(q) + "&limit=200");
        const d = await r.json();
        if (!d.ok) throw new Error(d.error || "搜索失败");
        setSearchDb(d.items || []);
        if (!(d.items || []).length) toast("未在历史库中找到关于 \"" + q + "\" 的动态");
      } catch (e) {
        toast("搜索失败: " + e.message, "error");
      } finally { setSearchBusy(false); }
    };

    const clearSearch = () => { setQuery(""); setSearchDb(null); };

    const [openKey, setOpenKey] = useState(null);
    // 筛选：user / group 互斥（选了某人就不再限组，选了组就不限人），都为 null 表示全部；kindOff 是被关掉的类型
    const [filter, setFilter] = useState(() => {
      const f = store.get("diting.filter", {}) || {};
      return { user: f.user || null, group: f.group || null, kindOff: new Set(Array.isArray(f.kindOff) ? f.kindOff : []) };
    });
    // 侧栏分组折叠：只记被手动收起的组名
    const [groupFold, setGroupFold] = useState(() => { const v = store.get("diting.groupFold", []); return new Set(Array.isArray(v) ? v : []); });
    useEffect(() => store.set("diting.groupFold", [...groupFold]), [groupFold]);
    const toggleFold = g => setGroupFold(prev => { const n = new Set(prev); n.has(g) ? n.delete(g) : n.add(g); return n; });
    // 日期折叠：只记用户手动点过的（非今天的），默认非今天折叠、今天展开
    const [toggled, setToggled] = useState(() => new Map(Object.entries(store.get("diting.collapsed", {}) || {})));
    const [newKeys, setNewKeys] = useState(() => new Set());
    const [pendingBelow, setPendingBelow] = useState(0);   // 用户不在底部时到达的新条数（FAB 上的 N）
    const [atBottom, setAtBottom] = useState(true);        // 不在底部时显示「回到最新」浮动按钮
    const [unread, setUnread] = useState(0);               // 页面不可见时到达的新条数（标签页标题）
    const mainRef = useRef(null);
    const followRef = useRef(false);   // 新条目到达时用户在底部 → 渲染完跟着滚到底
    const quitCloser = useRef(null);
    useEffect(() => { if (s.quit && quitCloser.current) quitCloser.current(); }, [s.quit]);
    const td = today();

    useEffect(() => store.set("diting.rail", rail), [rail]);
    useEffect(() => store.set("diting.filter", { user: filter.user, group: filter.group, kindOff: [...filter.kindOff] }), [filter]);
    useEffect(() => {
      const o = {}; for (const [d, v] of toggled) if (d !== td) o[d] = v;
      store.set("diting.collapsed", o);
    }, [toggled, td]);

    const isAtBottom = () => {
      const el = mainRef.current; if (!el) return true;
      return el.scrollHeight - el.scrollTop - el.clientHeight <= BOTTOM_SLACK;
    };
    const scrollToBottom = useCallback((smooth) => {
      const el = mainRef.current; if (!el) return;
      el.scrollTo({ top: el.scrollHeight, behavior: smooth ? "smooth" : "auto" });
      setPendingBelow(0);
      setAtBottom(true);
    }, []);

    // 从日报页切回列表：feed 隐藏期间滚动容器高度归零、位置丢失，回来一律回到最下面（最新）
    useLayoutEffect(() => {
      if (view === "feed" && s.loaded) scrollToBottom(false);
      else if (view === "mine" && mainRef.current) mainRef.current.scrollTop = 0;   // 我的评论是最新在上
    }, [view]);

    // 回底浮标放在「卡片右边缘 ↔ 滚动条」这条空档的正中间，别压在列表上。空档随窗口宽度/侧栏收起/
    // 卡片限宽变化，用 ResizeObserver 量出来写成 CSS 变量 --fab-right；空档太窄就贴着滚动条放。
    const calcFabRef = useRef(null);
    useEffect(() => {
      const main = mainRef.current; if (!main) return;
      const feed = main.querySelector(".feed"); if (!feed) return;
      const SIZE = 30;
      const calc = () => {
        const m = main.getBoundingClientRect(), f = feed.getBoundingClientRect();
        const inner = m.left + main.clientWidth;                       // 内容区右边缘（不含滚动条）
        const cardsRight = f.right - parseFloat(getComputedStyle(feed).paddingRight || 0);
        const gap = inner - cardsRight;
        // 空档放不下 30px 的圆就缩到 22px 为止，宁可小一点也不压到卡片上
        const size = gap >= SIZE + 6 ? SIZE : Math.max(22, Math.min(SIZE, Math.floor(gap - 4)));
        const center = cardsRight + gap / 2;
        main.style.setProperty("--fab-size", size + "px");
        main.style.setProperty("--fab-right", Math.max(2, Math.round(window.innerWidth - center - size / 2)) + "px");
        setAtBottom(isAtBottom());   // 折叠日期组/窗口变高让内容不再可滚时，浮标要跟着消失
      };
      calcFabRef.current = calc;
      calc();
      const ro = new ResizeObserver(calc);
      ro.observe(main); ro.observe(feed);
      window.addEventListener("resize", calc);
      return () => { ro.disconnect(); window.removeEventListener("resize", calc); };
    }, [s.loaded]);
    // 浮标每次出现前再量一次，兜住 ResizeObserver 没触发的情况（侧栏收起/紧凑模式切换/视图切回）
    useEffect(() => { if (calcFabRef.current) calcFabRef.current(); }, [atBottom, pendingBelow, view, rail, dense]);

    // 滚到底了就把 FAB 计数清掉
    useEffect(() => {
      const el = mainRef.current; if (!el) return;
      const h = () => {
        const b = isAtBottom();
        setAtBottom(b);
        if (b) setPendingBelow(0);
        if (el.scrollTop < 80 && viewRef.current === "feed") loadOlderRef.current();   // 别的视图滚到顶不该去翻隐藏着的动态列表
      };
      el.addEventListener("scroll", h, { passive: true });
      return () => el.removeEventListener("scroll", h);
    }, []);

    // 新动态到达：标「新」、算 FAB / 标题计数。筛选条件走 ref 拿最新值，避免 SSE effect 依赖它而反复重连。
    const filterRef = useRef(filter); filterRef.current = filter;
    // 用户名 -> 组名（未分组为 ""）。按组筛选时靠它判断条目归属；新动态到达时同样走 ref 拿最新值
    const groupOfUser = useMemo(() => Object.fromEntries(s.users.map(u => [u.name, u.group || ""])), [s.users]);
    const groupOfRef = useRef(groupOfUser); groupOfRef.current = groupOfUser;
    // 被设成「隐藏」的用户：照常抓取入库，但「全部」/分组视图里不显示，只有侧栏单独点他才看得到
    const hiddenUsers = useMemo(() => new Set(s.users.filter(u => u.hidden).map(u => u.name)), [s.users]);
    const hiddenRef = useRef(hiddenUsers); hiddenRef.current = hiddenUsers;
    const matches = (it, f, gmap, hid) => (f.user ? it.name === f.user : !(hid && hid.has(it.name)))
      && (!f.group || (gmap[it.name] || "") === (f.group === UNGROUPED ? "" : f.group))
      && !f.kindOff.has(it.kind);
    const onNew = useCallback((entries) => {
      const fresh = (entries || []).filter(e => e && e.key);
      if (!fresh.length) return;
      const wasAtBottom = isAtBottom();
      dispatch({ type: "append", items: fresh });
      setNewKeys(prev => { const n = new Set(prev); fresh.forEach(e => n.add(e.key)); return n; });
      setTimeout(() => setNewKeys(prev => { const n = new Set(prev); fresh.forEach(e => n.delete(e.key)); return n; }), NEW_MARK_MS);
      const visibleCount = fresh.filter(e => matches(e, filterRef.current, groupOfRef.current, hiddenRef.current)).length;
      if (document.visibilityState !== "visible") setUnread(u => u + visibleCount);
      if (wasAtBottom) {
        followRef.current = true;   // 由下面的 useLayoutEffect 在新卡片进 DOM 后立刻滚
      } else if (visibleCount) {
        setPendingBelow(n => n + visibleCount);
      }
      if (soundRef.current) {
        const users = usersRef.current || [];
        const pref = soundPrefRef.current;
        const ttsEntries = fresh.filter(e => {
          const u = users.find(x => x.name === e.name);
          return u && u.tts && !u.mute && !u.hidden;
        });
        if (ttsEntries.length) {
          if (ttsEntries.length > 3) {
            const last = ttsEntries[ttsEntries.length - 1];
            speakText(`收到${ttsEntries.length}条语音播报消息，最新一条：${formatEntrySpeech(last)}`,
                      { volume: pref.vol / 100, rate: pref.ttsRate });
          } else {
            for (const e of ttsEntries) {
              speakText(formatEntrySpeech(e), { volume: pref.vol / 100, rate: pref.ttsRate });
            }
          }
        }
        const isBackground = document.visibilityState !== "visible" || !document.hasFocus();
        if (isBackground) {
          // 一批里只响一声：取第一条没被静音/隐藏且未开启语音播报的动态，用它作者自己的提示音（没设就用默认音）
          let audible = null;
          for (const e of fresh) {
            const u = users.find(x => x.name === e.name);
            if (!u || (!(u.mute || u.hidden) && !u.tts)) { audible = u || {}; break; }
          }
          if (audible) {
            playSound(audible.sound || pref.name, pref.vol / 100);
          }
        }
      }
    }, [scrollToBottom]);

    // 启动：拉快照 + 开 SSE。断线重连成功后再拉一次快照补漏（EventSource 自己会重连）。
    useEffect(() => {
      let es, everOpened = false, alive = true;
      fetchSnapshot(dispatch).catch(() => {});
      es = new EventSource("/api/events");
      es.onopen = () => {
        if (!alive) return;
        dispatch({ type: "connected", value: true });
        if (everOpened) fetchSnapshot(dispatch).catch(() => {});
        everOpened = true;
      };
      es.onerror = () => alive && dispatch({ type: "connected", value: false });
      quitCloser.current = () => es.close();
      const on = (t, fn) => es.addEventListener(t, e => { try { fn(JSON.parse(e.data)); } catch (err) {} });
      on("history", d => dispatch({ type: "append", items: d }));
      on("new", onNew);
      on("status", d => dispatch({ type: "status", status: d }));
      on("market", d => dispatch({ type: "market", market: d }));
      on("cleared", () => { dispatch({ type: "cleared" }); setPendingBelow(0); });
      on("config", d => dispatch({ type: "config", users: d.users, groups: d.groups }));
      on("my_sync", setMySync);
      return () => { alive = false; es.close(); };
    }, [onNew]);

    // 跟随滚动：不用 requestAnimationFrame——标签页在后台时 rAF 不跑，切回来才追，体验像卡住
    useLayoutEffect(() => {
      if (followRef.current) { followRef.current = false; scrollToBottom(true); }
      const el = mainRef.current, p = prependRef.current;
      if (el && p) { prependRef.current = null; el.scrollTop = p.top + (el.scrollHeight - p.h); }
    }, [s.items, scrollToBottom]);

    // 首屏加载完滚到底（最新在最下面，和 tkinter 版一致）；字体晚到会撑高内容，就绪后再补滚一次
    useEffect(() => {
      if (!s.loaded) return;
      scrollToBottom(false);
      if (document.fonts && document.fonts.ready) document.fonts.ready.then(() => scrollToBottom(false));
    }, [s.loaded, scrollToBottom]);

    // 标签页标题带未读数，切回页面清零——放副屏时一眼能看到
    useEffect(() => { document.title = unread ? "(" + unread + ") 谛听" : "谛听"; }, [unread]);

    const colorMap = useMemo(() => Object.fromEntries(s.users.filter(u => u.color).map(u => [u.name, u.color])), [s.users]);
    const colorOf = useCallback(n => colorMap[n], [colorMap]);
    const todayCount = useMemo(() => {
      const m = {}; let all = 0;
      for (const i of s.items) if (i.time.startsWith(td)) { m[i.name] = (m[i.name] || 0) + 1; if (!hiddenUsers.has(i.name)) all++; }
      return { m, all };
    }, [s.items, td, hiddenUsers]);

    const activeQuery = query.trim();
    const shown = useMemo(() => s.items.filter(i => matches(i, filter, groupOfUser, hiddenUsers)), [s.items, filter, groupOfUser, hiddenUsers]);

    const filteredShown = useMemo(() => {
      if (searchDb !== null) return filter.user ? searchDb : searchDb.filter(i => !hiddenUsers.has(i.name));
      if (!activeQuery) return shown;
      const q = activeQuery.toLowerCase();
      return shown.filter(i =>
        (i.content && i.content.toLowerCase().includes(q)) ||
        (i.name && i.name.toLowerCase().includes(q)) ||
        (i.bar && i.bar.toLowerCase().includes(q))
      );
    }, [searchDb, activeQuery, shown, filter.user, hiddenUsers]);

    // 按日期分组，升序：旧日期在上、今天在最下面
    const groups = useMemo(() => {
      const g = new Map();
      for (const i of filteredShown) {
        const d = i.time.slice(0, 10) || "未知日期";
        if (!g.has(d)) g.set(d, []);
        g.get(d).push(i);
      }
      return [...g.entries()].sort((a, b) => a[0].localeCompare(b[0]));
    }, [filteredShown]);

    const collapsedOf = d => {
      if (activeQuery || searchDb !== null) return false;
      if (firstUnreadKey && groups.some(([gDate, gList]) => gDate === d && gList.some(it => it.key === firstUnreadKey))) return false;
      return toggled.has(d) ? toggled.get(d) : d !== td;
    };
    const toggleDate = d => setToggled(m => { const n = new Map(m); n.set(d, !collapsedOf(d)); return n; });
    const setUser = u => setFilter(f => ({ ...f, group: null, user: f.user === u ? null : u }));
    const setGroup = g => setFilter(f => ({ ...f, user: null, group: f.group === g ? null : g }));
    const toggleKind = k => setFilter(f => { const n = new Set(f.kindOff); n.has(k) ? n.delete(k) : n.add(k); return { ...f, kindOff: n }; });
    const filtering = filter.user || filter.group || filter.kindOff.size > 0;
    // 侧栏分组视图：按 s.groups 顺序收纳，未分组的用户放最后；没定义任何分组时退化成平铺
    const sideGroups = useMemo(() => {
      if (!s.groups.length) return null;
      const buckets = new Map(s.groups.map(g => [g.name, { ...g, users: [] }]));
      const rest = [];
      for (const u of s.users) (u.group && buckets.has(u.group) ? buckets.get(u.group).users : rest).push(u);
      const out = [...buckets.values()];
      if (rest.length) out.push({ name: UNGROUPED, color: null, users: rest, ungrouped: true });
      return out;
    }, [s.groups, s.users]);
    const userRow = (u, nested) => html`
      <button key=${u.uid + u.name} class=${"urow" + (filter.user === u.name ? " on" : "") + (nested ? " nested" : "") + (u.hidden ? " hid" : "")}
              title=${u.name + "（今日 " + (todayCount.m[u.name] || 0) + " 条）" + (u.hidden ? "·已隐藏，「全部」里不显示" : "")} onClick=${() => setUser(u.name)}>
        <span class=${"sw" + (!u.color ? " default-bg" : "")} style=${{ background: u.color || "var(--line-strong)" }}>
          ${userInitial(u.name)}
        </span>
        <span class="nm"><span>${u.name}</span>${u.hidden ? I.eyeOff : u.mute && I.mute}${u.tts && !u.mute && !u.hidden && html`<span class="tag-mini">语音</span>`}${u.check_appends && html`<span class="tag-mini">追加</span>`}</span>
        <span class="cnt">${todayCount.m[u.name] || 0}</span>
      </button>`;

    const stockDict = useMemo(() => {
      const dict = { ...POPULAR_STOCKS };
      for (const it of s.items) {
        if (!it) continue;
        let code = "";
        if (it.link) {
          const m = /news,(\d{6})/i.exec(it.link);
          if (m) code = m[1];
        }
        if (it.bar && it.bar !== "—") {
          if (code) {
            dict[it.bar] = code;
            if (it.bar.endsWith("吧")) {
              const nm = it.bar.slice(0, -1);
              if (nm.length >= 2) dict[nm] = code;
            }
          }
        }
        if (it.content) {
          const tagRe = /\$([^\$\r\n\(\)]+?)\((?:[A-Za-z]{2})?(\d{6})\)\$/g;
          let tm;
          while ((tm = tagRe.exec(it.content)) !== null) {
            const nm = tm[1].trim();
            const c = tm[2];
            if (nm.length >= 2 && nm.length <= 8) {
              dict[nm] = c;
              dict[nm + "吧"] = c;
            }
          }
        }
      }
      return dict;
    }, [s.items]);

    const stockRegex = useMemo(() => buildStockRegex(stockDict), [stockDict]);

    const st = s.status;
    return html`
      <div class=${"app" + (rail ? " rail" : "") + (dense ? " dense" : "") + (showMarket ? " with-mkt" : "") + (lightbox ? " lb-open" : "")}>
        ${showMarket && html`<${MarketStrip} data=${s.market} onHide=${() => setShowMarket(false)}/>`}
        <header class="topbar">
          <div class="brand">
            <button class="iconbtn" title=${rail ? "展开侧栏" : "收起侧栏"} onClick=${() => setRail(r => !r)}>${I.menu}</button>
            <span class="brand-mark">谛听</span>
          </div>
          <div class="status" title=${st.text}>
            <span class=${"dot" + (st.running && s.connected ? "" : " paused")}/>
            <span class="lbl">
              <span class="lbl-main">${!s.connected ? "已断开" : st.running ? "运行中" : "已停止"}</span>
              ${st.last_check && html`<span class="lbl-sub"> · 上次检查</span>`}
            </span>
            ${st.last_check && html` <time>${st.last_check}</time>`}
          </div>

          <div class="search-wrap">
            <span class="search-icon">${I.search}</span>
            <input ref=${searchInputRef} class="search-input" placeholder="搜索关键词、股票或博主... (/)"
                   value=${query}
                   onInput=${e => { setQuery(e.target.value); if (searchDb !== null) setSearchDb(null); }}
                   onKeyDown=${e => {
                     if (e.key === "Enter") doDbSearch();
                     if (e.key === "Escape") { clearSearch(); searchInputRef.current && searchInputRef.current.blur(); }
                   }}/>
            ${query && html`<button class="search-clear" title="清空搜索 (Esc)" onClick=${clearSearch}>${I.x}</button>`}
          </div>

          <span class="spacer"/>
          <div class="tb-actions">
            <button class=${"btn quiet only-wide" + (sound ? "" : " muted")}
                    title=${sound ? "声音提示：开启（后台有新动态时响铃）" : "声音提示：关闭（点击开启）"}
                    onClick=${toggleSound}>
              ${sound ? I.volume : I.volumeX}
            </button>
            <button class=${"btn quiet only-wide" + (dense ? " active" : "")} title=${dense ? "切到标准卡片模式" : "切到紧凑模式"} onClick=${toggleDense}>
              ${dense ? I.cards : I.rows}
            </button>
            ${!showMarket && html`<button class="btn quiet only-wide" title="显示大盘条" onClick=${() => setShowMarket(true)}>${I.chart}</button>`}
            <button class="btn" title=${st.running ? "停止监控" : "开始监控"} onClick=${act.toggleRun} disabled=${!s.connected}>
              ${st.running ? I.pause : I.play}<span class="lbl">${st.running ? "停止监控" : "开始监控"}</span>
            </button>
            <button class=${"btn" + (view === "summary" ? " active" : "")} title=${view === "summary" ? "返回动态列表" : "AI 日报：让模型总结某人一天的动态"} onClick=${() => switchView("summary")} disabled=${!s.loaded}>${I.doc}<span class="lbl">${view === "summary" ? "动态" : "日报"}</span></button>
            <button class=${"btn only-wide" + (view === "mine" ? " active" : "")} title=${view === "mine" ? "返回动态列表" : "我的评论：自己账号的全部历史评论，含回复给谁"} onClick=${() => switchView("mine")} disabled=${!s.loaded}>${I.chat}<span class="lbl">${view === "mine" ? "动态" : "我的"}</span></button>
            <button class="btn" title="用户设置" onClick=${() => setDrawer(true)} disabled=${!s.loaded}>${I.gear}<span class="lbl">设置</span></button>
            <button class="btn quiet only-wide" title="测试通知" onClick=${act.test}>${I.bell}</button>
            <button class="btn quiet only-wide" title="清空列表" onClick=${act.clear}>${I.trash}</button>
            <button class="btn quiet only-wide" title=${isDarkNow(theme) ? "切到浅色" : "切到深色"} onClick=${toggleTheme}>${isDarkNow(theme) ? I.sun : I.moon}</button>
            ${fsSupported && html`<button class="btn quiet only-wide" title=${fs ? "退出全屏" : "全屏（平板盯盘去掉地址栏）"} onClick=${toggleFs}>${fs ? I.shrink : I.expand}</button>`}
            <button class="btn quiet only-wide" title="退出程序" onClick=${act.quit}>${I.power}</button>
            <div class="menu-wrap only-narrow">
              <button class="btn quiet" title="更多" onClick=${e => { e.stopPropagation(); setMenu(m => !m); }}>${I.more}</button>
              ${menu && html`
                <div class="menu" onClick=${e => e.stopPropagation()}>
                  <button onClick=${() => { setMenu(false); switchView("mine"); }}>${I.chat}${view === "mine" ? "返回动态列表" : "我的评论"}</button>
                  <hr/>
                  <button onClick=${() => { setMenu(false); toggleSound(); }}>${sound ? I.volume : I.volumeX}${sound ? "声音提示：开" : "声音提示：关"}</button>
                  <button onClick=${() => { setMenu(false); toggleDense(); }}>${dense ? I.cards : I.rows}${dense ? "卡片模式" : "紧凑模式"}</button>
                  <button onClick=${() => { setMenu(false); setShowMarket(v => !v); }}>${I.chart}${showMarket ? "隐藏大盘" : "显示大盘"}</button>
                  <button onClick=${() => { setMenu(false); act.test(); }}>${I.bell}测试通知</button>
                  <button onClick=${() => { setMenu(false); act.clear(); }}>${I.trash}清空列表</button>
                  <button onClick=${() => { setMenu(false); toggleTheme(); }}>${isDarkNow(theme) ? I.sun : I.moon}${isDarkNow(theme) ? "浅色模式" : "深色模式"}</button>
                  ${fsSupported && html`<button onClick=${() => { setMenu(false); toggleFs(); }}>${fs ? I.shrink : I.expand}${fs ? "退出全屏" : "全屏"}</button>`}
                  <hr/>
                  <button class="danger" onClick=${() => { setMenu(false); act.quit(); }}>${I.power}退出程序</button>
                </div>`}
            </div>
          </div>
        </header>

        <nav class="side">
          <div>
            <h4>监控用户</h4>
            <div class="ulist">
              <button class=${"urow" + (!filter.user && !filter.group ? " on" : "")} title="全部用户" onClick=${() => setFilter(f => ({ ...f, user: null, group: null }))}>
                <span class="sw all" style=${{ background: "var(--line-strong)" }}>全</span>
                <span class="nm"><span>全部</span></span>
                <span class="cnt">${todayCount.all}</span>
              </button>
              ${!sideGroups && s.users.map(u => userRow(u))}
              ${sideGroups && sideGroups.map(g => {
                const cnt = g.users.reduce((n, u) => n + (u.hidden ? 0 : (todayCount.m[u.name] || 0)), 0);
                const folded = groupFold.has(g.name);
                const on = filter.group === g.name;
                return html`
                  <div key=${"g:" + g.name} class=${"ugroup" + (folded ? " folded" : "") + (g.ungrouped ? " ungrouped" : "")}>
                    <div class=${"grow" + (on ? " on" : "")} style=${g.color ? { "--gc": g.color } : undefined}>
                      <button class="gfold" title=${folded ? "展开分组" : "收起分组"} onClick=${() => toggleFold(g.name)}>
                        <span class=${"chev" + (folded ? " closed" : "")}>${I.chev}</span>
                      </button>
                      <button class="gmain" title=${(g.ungrouped ? "只看未分组用户" : "只看「" + g.name + "」") + "（今日 " + cnt + " 条）"}
                              onClick=${() => setGroup(g.name)}>
                        <span class="gsw">${g.ungrouped ? "·" : userInitial(g.name)}</span>
                        <span class="nm"><span>${g.ungrouped ? "未分组" : g.name}</span><span class="gn">${g.users.length}</span></span>
                        <span class="cnt">${cnt}</span>
                      </button>
                    </div>
                    ${!folded && g.users.map(u => userRow(u, true))}
                    ${!folded && !g.users.length && html`<p class="gempty">还没有成员，在「设置」里给用户选分组</p>`}
                  </div>`;
              })}
            </div>
          </div>
          <div class="divider"/>
          <div>
            <h4>动态类型</h4>
            <div class="kinds">
              ${["发帖", "评论", "转发", "追加"].map(k => html`
                <button key=${k} class=${"chip " + (filter.kindOff.has(k) ? "off" : "on")} style=${{ "--c": KINDS[k].fg, "--kbg": KINDS[k].bg }}
                        title=${k} onClick=${() => toggleKind(k)}><i/><span>${k}</span></button>`)}
            </div>
          </div>
          <div class="side-foot">
            轮询间隔 <b>${s.config.poll_interval_seconds || "—"} s</b> · 查追加 <b>${s.config.append_check_interval_seconds || "—"} s</b><br/>
            列表 <b>${s.items.length.toLocaleString()}</b> 条${filtering ? html`，显示 <b>${filteredShown.length}</b>` : ""}
          </div>
        </nav>

        <main class="main" ref=${mainRef}>
          ${s.loaded && !s.connected && !s.quit && html`<div class="banner">已与后台断开，正在重连…（重连后会自动补齐漏掉的动态）</div>`}
          ${view === "summary" && s.loaded && html`<${SummaryView} users=${s.users} initialUser=${filter.user} toast=${toast} onOpenAi=${() => setAiDrawer(true)} aiVersion=${aiVersion}/>`}
          ${view === "mine" && s.loaded && html`<${MineView} syncEvent=${mySync} toast=${toast} stockDict=${stockDict} stockRegex=${stockRegex}/>`}
          <div class="feed" hidden=${view !== "feed"}>
            ${searchDb !== null && html`
              <div class="search-banner">
                <span>在历史数据库中找到 <b>${searchDb.length}</b> 条关于 "<b>${query}</b>" 的记录</span>
                <button class="btn quiet" onClick=${clearSearch}>返回全部动态</button>
              </div>`}
            ${searchDb === null && activeQuery && html`
              <div class="search-banner">
                <span>当前已加载列表中匹配到 <b>${filteredShown.length}</b> 条关于 "<b>${query}</b>" 的动态</span>
                <button class="btn quiet" disabled=${searchBusy} onClick=${doDbSearch}>${searchBusy ? "检索中…" : "检索全库历史 ↵"}</button>
              </div>`}

            ${!s.loaded && html`<p class="empty">${st.text}</p>`}
            ${s.loaded && s.hasMore && searchDb === null && !activeQuery && html`
              <div class="older">
                <button class="btn quiet" disabled=${olderBusy} onClick=${loadOlder}>${olderBusy ? "加载中…" : "加载更早的记录"}</button>
              </div>`}
            ${groups.map(([d, list]) => html`
              <${DateGroup} key=${d} date=${d} list=${list} isToday=${d === td} collapsed=${collapsedOf(d)}
                            onToggle=${() => toggleDate(d)} colorOf=${colorOf} openKey=${openKey} setOpenKey=${setOpenKey} newKeys=${newKeys} dense=${dense} kw=${activeQuery}
                            firstUnreadKey=${firstUnreadKey} dividerTime=${dividerTime} onClearDivider=${() => setFirstUnreadKey(null)}
                            stockDict=${stockDict} stockRegex=${stockRegex} onOpenImage=${openImage}/>`)}
            ${s.loaded && !s.items.length && html`<p class="empty">还没有任何动态。</p>`}
            ${s.loaded && s.items.length > 0 && !filteredShown.length && html`<p class="empty">当前筛选/搜索下没有动态。<button class="link" onClick=${() => { clearSearch(); setFilter({ user: null, group: null, kindOff: new Set() }); }}>清除筛选与搜索</button></p>`}
          </div>
          ${view === "feed" && (pendingBelow > 0 || !atBottom) && html`
            <button class="fab" title=${pendingBelow > 0 ? pendingBelow + " 条新动态在下面，点击回到最新" : "回到最下方（最新）"} onClick=${() => scrollToBottom(true)}>
              ${I.down}${pendingBelow > 0 && html`<b class="n">${pendingBelow > 99 ? "99+" : pendingBelow}</b>`}
            </button>`}
        </main>

        ${drawer && html`<${Drawer} users=${s.users} groups=${s.groups} config=${s.config} sound=${sound} onToggleSound=${updateSound} soundName=${soundName} onSoundName=${setSoundName} soundVol=${soundVol} onSoundVol=${setSoundVol} ttsRate=${ttsRate} onTtsRate=${setTtsRate} onClose=${() => setDrawer(false)} onSaved=${() => fetchSnapshot(dispatch).catch(() => {})} toast=${toast}/>`}
        ${aiDrawer && html`<${AiDrawer} onClose=${() => setAiDrawer(false)} toast=${toast} onSaved=${() => setAiVersion(v => v + 1)}/>`}
        <${Toast} msg=${msg}/>
        ${lightbox && html`<${Lightbox} state=${lightbox} onClose=${() => setLightbox(null)}
                                       onIndex=${i => setLightbox(lb => (lb ? { ...lb, index: i } : lb))}/>`}
        ${s.quit && html`
          <div class="scrim quit">
            <div class="quit-box">
              <span class="brand-mark">谛听</span>
              <p>程序已退出，可以关掉这个标签页了。<br/>要重新开始监控，请再运行一次 <code>server.py</code>（或双击 run_gui.bat）。</p>
            </div>
          </div>`}
      </div>`;
  }

  ReactDOM.createRoot(document.getElementById("root")).render(html`<${App}/>`);

})();
