// 顶部大盘条（三大指数、两市成交额、昨日同时段量比、KOSPI 迷你分时、独立北京时间时钟）

import React, { useEffect, useState } from "react";
import type { MarketKospi, MarketPayload, MarketPhase } from "../types/domain";
import { Icons } from "./Icons";
import { WindowControls } from "./WindowControls";

const PHASE_META: Record<MarketPhase, { cls: string; lbl: string }> = {
  pre: { cls: "pre", lbl: "集合竞价" },
  open: { cls: "", lbl: "盘中" },
  lunch: { cls: "off", lbl: "午间休市" },
  closed: { cls: "off", lbl: "已收盘" },
  holiday: { cls: "off", lbl: "休市" },
};

const BJ_FMT = new Intl.DateTimeFormat("zh-CN", {
  timeZone: "Asia/Shanghai",
  hour12: false,
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
});

function fmtPct(p: number): string {
  return `${p > 0 ? "+" : ""}${p.toFixed(2)}%`;
}

function fmtDiff(yuan: number): string {
  const sign = yuan > 0 ? "+" : yuan < 0 ? "−" : "";
  return `${sign}${Math.round(Math.abs(yuan) / 1e8)}亿`;
}

/** 独立北京时间时钟组件：每秒仅重绘自身，绝不触发外层列表重渲染 */
const BeijingClock = React.memo(function BeijingClock({ title }: { title?: string }) {
  const [now, setNow] = useState<Date>(() => new Date());

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    const tick = () => {
      setNow(new Date());
      timer = setTimeout(tick, 1000 - (Date.now() % 1000) + 5);
    };
    timer = setTimeout(tick, 1000 - (Date.now() % 1000) + 5);
    return () => clearTimeout(timer);
  }, []);

  return (
    <time className="clock" title={title}>
      {BJ_FMT.format(now)}
    </time>
  );
});

/** KOSPI 迷你分时图（横轴固定全天 131 桶，虚线为昨收） */
function KospiSpark({ k }: { k: MarketKospi }) {
  const line = k.line;
  if (!line || line.length < 2) return null;
  const prev = k.prev ?? line[0];
  const n = Math.max(2, k.slots || line.length);
  const H = 20;
  const pad = 2;

  let lo = Math.min(prev, ...line);
  let hi = Math.max(prev, ...line);
  if (hi - lo < 1e-6) {
    hi += 1;
    lo -= 1;
  }

  const y = (v: number) => (pad + ((hi - v) / (hi - lo)) * (H - 2 * pad)).toFixed(2);
  const pts = line.map((v, i) => `${i},${y(v)}`).join(" ");
  const last = line[line.length - 1];
  const cls = last > prev ? "up" : last < prev ? "dn" : "flat";

  return (
    <svg
      className={`spark ${cls}`}
      viewBox={`0 0 ${n - 1} ${H}`}
      preserveAspectRatio="none"
      aria-hidden="true"
    >
      <line className="base" x1={0} x2={n - 1} y1={y(prev)} y2={y(prev)} />
      <polyline points={pts} />
    </svg>
  );
}

export interface MarketStripProps {
  data: MarketPayload | null;
  onHide: () => void;
  isDesktop?: boolean;
}

export const MarketStrip = React.memo(function MarketStrip({
  data,
  onHide,
  isDesktop = false,
}: MarketStripProps) {
  if (!data) {
    return (
      <div className={`mkt${isDesktop ? " is-desktop" : ""}`} data-tauri-drag-region>
        <div className="mkt-data" data-tauri-drag-region>
          <span className="seg" data-tauri-drag-region>
            <span className="muted">行情加载中…</span>
          </span>
        </div>
        <span className="seg tail" data-tauri-drag-region>
          <BeijingClock title="北京时间" />
          <button className="xbtn" title="隐藏大盘条" onClick={onHide}>
            {Icons.x}
          </button>
        </span>
        {isDesktop && <WindowControls />}
      </div>
    );
  }

  const ph = PHASE_META[data.phase] ?? PHASE_META.closed;
  const stale = data.phase === "closed" || data.phase === "holiday" || Boolean(data.err);
  const vol = data.vol;

  let w1 = 100;
  let w2 = 100;
  if (vol) {
    const a = Math.max(0, 1 + vol.ratio);
    if (a >= 1) w2 = 100 / a;
    else w1 = a * 100;
  }

  return (
    <div
      className={`mkt${stale ? " stale" : ""}${isDesktop ? " is-desktop" : ""}`}
      title={data.trade_date ? `交易日 ${data.trade_date}` : undefined}
      data-tauri-drag-region
    >
      <div className="mkt-data" data-tauri-drag-region>
        <span className="seg">
          <span className="phase">
            <span className={`dot${ph.cls ? " " + ph.cls : ""}`} />
            <span className="ph-lbl">{ph.lbl}</span>
          </span>
        </span>

        <span className="seg">
          {data.idx.map((o, i) => {
            const dir = o.chg > 0 ? "up" : o.chg < 0 ? "dn" : "flat";
            const extra = i >= 3 ? " extra" : i === 2 ? " third" : "";
            return (
              <span key={o.code} className={`idx ${dir}${extra}`}>
                <span className="nm">{o.nm}</span>
                <span className="px">{o.px.toFixed(2)}</span>
                <span className="chg">{fmtPct(o.chg)}</span>
              </span>
            );
          })}
        </span>

        {data.amt > 0 && (
          <span className="seg amt">
            <span className="lb">两市</span>
            <span className="v">
              {data.amt >= 1e12 ? (
                <>
                  {(data.amt / 1e12).toFixed(2)}
                  <span className="unit">万亿</span>
                </>
              ) : (
                <>
                  {Math.round(data.amt / 1e8)}
                  <span className="unit">亿</span>
                </>
              )}
            </span>
          </span>
        )}

        {vol ? (
          <span
            className="seg vol"
            title={`两市成交额 ${vol.vs}：${fmtDiff(vol.diff)}（${fmtPct(vol.ratio * 100)}）`}
          >
            {vol.tag === "more" && <span className="tag more">▲ 放量</span>}
            {vol.tag === "less" && <span className="tag less">▼ 缩量</span>}
            <span className="d">{fmtDiff(vol.diff)}</span>
            <span className="pct">{fmtPct(vol.ratio * 100)}</span>
            <span className="vs">{vol.vs}</span>
            <span className="bars">
              <i className="today" style={{ width: `${w1}%` }} />
              <i style={{ width: `${w2}%` }} />
            </span>
          </span>
        ) : data.phase === "pre" ? (
          <span className="seg vol">
            <span className="muted">待开盘</span>
          </span>
        ) : null}

        {data.kospi && (
          <span
            className={`seg kospi${data.kospi.open ? "" : " closed"}`}
            title={`韩国 KOSPI${data.kospi.open ? " · 交易中" : " · 已休市"}`}
          >
            <span
              className={`idx ${data.kospi.chg > 0 ? "up" : data.kospi.chg < 0 ? "dn" : "flat"}`}
            >
              <span className="nm">
                <span className="lg">KOSPI</span>
                <span className="sm">韩</span>
              </span>
              <span className="px">{data.kospi.px.toFixed(2)}</span>
              <span className="chg">{fmtPct(data.kospi.chg)}</span>
            </span>
            <KospiSpark k={data.kospi} />
          </span>
        )}

        {data.err && (
          <span className="seg">
            <span className="err" title={data.err}>
              {data.err}
            </span>
          </span>
        )}
      </div>

      <span className="seg tail" data-tauri-drag-region>
        <BeijingClock title={data.at ? `北京时间 · 行情 ${data.at}` : "北京时间"} />
        <button className="xbtn" title="隐藏大盘条" onClick={onHide}>
          {Icons.x}
        </button>
      </span>
      {isDesktop && <WindowControls />}
    </div>
  );
});
