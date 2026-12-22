// 热门股票词典、8 种股票代码识别、增量词典构建与外链行情渲染

import React, { type ReactNode } from "react";
import type { MessageEntry } from "../types/domain";
import { highlightText } from "./content";

export const POPULAR_STOCKS: Readonly<Record<string, string>> = {
  // 光模块 / CPO / AI 硬件
  中际旭创: "300308",
  新易盛: "300502",
  天孚通信: "300394",
  工业富联: "601138",
  中科曙光: "603019",
  浪潮信息: "000977",
  软通动力: "301236",
  胜宏科技: "300476",
  // 芯片 / 半导体 / 算力
  寒武纪: "688256",
  海光信息: "688041",
  中芯国际: "688981",
  北方华创: "002371",
  兆易创新: "603986",
  韦尔股份: "603501",
  澜起科技: "688008",
  // 新能源 / 电池 / 汽车
  宁德时代: "300750",
  比亚迪: "002594",
  赛力斯: "601127",
  长安汽车: "000625",
  江淮汽车: "600418",
  长城汽车: "601633",
  亿纬锂能: "300014",
  // 白酒 / 消费
  贵州茅台: "600519",
  五粮液: "000858",
  泸州老窖: "000568",
  山西汾酒: "600809",
  // 券商 / 金融
  东方财富: "300059",
  同花顺: "300033",
  指南针: "300803",
  中信证券: "600030",
  中国平安: "601318",
  招商银行: "600036",
  // 消费电子 / PCB / 铜箔材料
  立讯精密: "002475",
  歌尔股份: "002241",
  沪电股份: "002463",
  生益科技: "600183",
  铜冠铜箔: "301217",
  德福科技: "301511",
  致尚科技: "301486",
  金牛化工: "600722",
  莲花控股: "600186",
  诺德股份: "600110",
  桂林旅游: "000978",
  // 资源 / 红利
  紫金矿业: "601899",
  洛阳钼业: "603993",
  长江电力: "600900",
  中国神华: "601088",
  中国移动: "600941",
  中国海油: "600938",
  药明康德: "603259",
  // 核心指数
  上证指数: "000001",
  沪深300: "000300",
  创业板指: "399006",
  科创50: "000688",
};

export interface StockMatchInfo {
  text: string;
  name: string;
  code: string;
  market: string;
}

export function getMarket(code: string): string {
  if (!code || code.length !== 6) return "sh";
  if (/^(?:60[0135]|68[89]|900|51|56|58)/.test(code)) return "sh";
  if (/^(?:00[0123]|30[01]|200|15|16)/.test(code)) return "sz";
  if (/^(?:920|8[378]|43)/.test(code)) return "bj";
  return "sh";
}

export function getStockQuoteUrl(code: string, market?: string): string {
  const m = (market || getMarket(code)).toLowerCase();
  if (m === "bj") return `https://quote.eastmoney.com/concept/bj${code}.html`;
  return `https://quote.eastmoney.com/${m}${code}.html`;
}

/** 识别 8 种常见 A 股代码与股票名称写法 */
export function parseStockMatch(
  matchText: string,
  stockDict: Readonly<Record<string, string>>,
): StockMatchInfo | null {
  if (!matchText) return null;

  // 1. $Name(Code)$ 如 $莲花控股(SH600186)$
  let m = /^\$([^\$\r\n()]+?)\((?:([A-Za-z]{2}))?(\d{6})\)\$$/.exec(matchText);
  if (m) {
    const [, name, market, code] = m;
    return { text: matchText, name: name.trim(), code, market: market || getMarket(code) };
  }

  // 2. Name(Code) / Name（Code）如 莲花控股(600186) 或 德福科技（SZ301511）
  m = /^([^\r\n()（）]+?)[（(](?:([A-Za-z]{2}))?(\d{6})[）)]$/.exec(matchText);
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
  if (m) {
    const name = m[1].trim();
    const code = stockDict[name];
    if (code) {
      return { text: matchText, name, code, market: getMarket(code) };
    }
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

  // 8. 词典中的股票名称或股吧名
  const dictCode = stockDict[matchText];
  if (dictCode) {
    return { text: matchText, name: matchText, code: dictCode, market: getMarket(dictCode) };
  }

  return null;
}

export function buildStockRegex(stockDict: Readonly<Record<string, string>>): RegExp {
  const names = Object.keys(stockDict)
    .filter((k) => k.length >= 2)
    .sort((a, b) => b.length - a.length);
  const namePattern = names.map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|");
  const patterns = [
    "(\\$[^\\$\\r\\n()]+?\\((?:[A-Za-z]{2})?\\d{6}\\)\\$)",
    "([\\u4e00-\\u9fa5A-Za-z0-9]{2,8}[（(](?:[A-Za-z]{2})?\\d{6}[）)])",
    "(\\$[^\\$\\r\\n]{2,12}\\$)",
    "(?<![0-9a-zA-Z])((?:SH|SZ|BJ)\\d{6})(?![0-9a-zA-Z])",
    "(?<![0-9a-zA-Z])(\\d{6}\\.(?:SH|SZ|BJ))(?![0-9a-zA-Z])",
    "(?<![0-9a-zA-Z])(60[0135]\\d{3}|68[89]\\d{3}|00[0123]\\d{3}|30[01]\\d{3}|920\\d{3}|8[37]\\d{4}|43\\d{4}|51\\d{4}|15\\d{4}|16\\d{4})(?![0-9a-zA-Z])",
  ];
  if (namePattern) patterns.push(`(${namePattern})`);
  return new RegExp(patterns.join("|"), "gi");
}

const NEWS_CODE_RE = /news,(\d{6})/i;
const CONTENT_TAG_RE = /\$([^\$\r\n()]+?)\((?:[A-Za-z]{2})?(\d{6})\)\$/g;

export interface StockSnapshot {
  dict: Readonly<Record<string, string>>;
  regex: RegExp;
}

/**
 * 增量股票词典缓存：只扫描新出现的条目，且仅在发现新映射时才重建正则，
 * 避免 2.5 万条历史列表在每次新推送到达时全量扫描。
 */
export class IncrementalStockDict {
  private seenKeys = new Set<string>();
  private dict: Record<string, string> = { ...POPULAR_STOCKS };
  private snapshot: StockSnapshot;

  constructor() {
    this.snapshot = {
      dict: { ...this.dict },
      regex: buildStockRegex(this.dict),
    };
  }

  ingest(items: readonly MessageEntry[]): StockSnapshot {
    let dirty = false;

    for (const it of items) {
      if (!it || !it.key || this.seenKeys.has(it.key)) continue;
      this.seenKeys.add(it.key);

      let code = "";
      if (it.link) {
        const m = NEWS_CODE_RE.exec(it.link);
        if (m) code = m[1];
      }

      if (it.bar && it.bar !== "—" && code) {
        if (this.dict[it.bar] !== code) {
          this.dict[it.bar] = code;
          dirty = true;
        }
        if (it.bar.endsWith("吧")) {
          const nm = it.bar.slice(0, -1);
          if (nm.length >= 2 && this.dict[nm] !== code) {
            this.dict[nm] = code;
            dirty = true;
          }
        }
      }

      if (it.content && it.content.includes("$")) {
        CONTENT_TAG_RE.lastIndex = 0;
        let tm: RegExpExecArray | null;
        while ((tm = CONTENT_TAG_RE.exec(it.content)) !== null) {
          const nm = tm[1].trim();
          const c = tm[2];
          if (nm.length >= 2 && nm.length <= 8) {
            if (this.dict[nm] !== c) {
              this.dict[nm] = c;
              dirty = true;
            }
            const barKey = `${nm}吧`;
            if (this.dict[barKey] !== c) {
              this.dict[barKey] = c;
              dirty = true;
            }
          }
        }
      }
    }

    if (dirty) {
      const nextDict = { ...this.dict };
      this.snapshot = {
        dict: nextDict,
        regex: buildStockRegex(nextDict),
      };
    }

    return this.snapshot;
  }

  current(): StockSnapshot {
    return this.snapshot;
  }
}

/** 渲染带股票行情外链与搜索高亮的正文片段，点击行情链接统一走 transport.openExternalUrl */
export function renderRichContent(
  text: string,
  kw: string,
  stockDict: Readonly<Record<string, string>>,
  stockRegex: RegExp | null,
  onOpenExternal: (url: string) => void,
): ReactNode {
  if (!text) return "";
  if (!stockRegex) return highlightText(text, kw);

  const elements: ReactNode[] = [];
  let lastIdx = 0;
  let m: RegExpExecArray | null;
  stockRegex.lastIndex = 0;

  while ((m = stockRegex.exec(text)) !== null) {
    if (m.index > lastIdx) {
      elements.push(highlightText(text.slice(lastIdx, m.index), kw));
    }
    const matchText = m[0];
    const info = parseStockMatch(matchText, stockDict);
    if (info && info.code) {
      const url = getStockQuoteUrl(info.code, info.market);
      const isTag = matchText.startsWith("$") && matchText.endsWith("$");
      const tip = info.name
        ? `查看 ${info.name} (${info.code}) 行情`
        : `查看 ${info.code} 行情`;
      elements.push(
        React.createElement(
          "a",
          {
            className: `stock-link${isTag ? " stock-tag" : ""}`,
            href: url,
            title: tip,
            key: `st-${m.index}`,
            onClick: (e: React.MouseEvent<HTMLAnchorElement>) => {
              e.preventDefault();
              e.stopPropagation();
              onOpenExternal(url);
            },
          },
          highlightText(matchText, kw),
        ),
      );
    } else {
      elements.push(highlightText(matchText, kw));
    }
    lastIdx = stockRegex.lastIndex;
  }

  if (lastIdx < text.length) {
    elements.push(highlightText(text.slice(lastIdx), kw));
  }

  return elements.length === 1 ? elements[0] : elements;
}
