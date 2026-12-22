// 单条动态卡片（React.memo 隔离渲染；点击外链统一走 transport.openExternalUrl）

import React, { useMemo } from "react";
import { KINDS } from "../store/feedStore";
import type { MessageEntry } from "../types/domain";
import { formatTimeHM, highlightText, splitCtx } from "../utils/content";
import { getStockQuoteUrl, renderRichContent } from "../utils/stock";
import { ImageStrip } from "./ImageStrip";

export interface FeedCardProps {
  item: MessageEntry;
  color?: string;
  open: boolean;
  isNew: boolean;
  isFocused: boolean;
  dense: boolean;
  kw: string;
  stockDict: Readonly<Record<string, string>>;
  stockRegex: RegExp | null;
  imageUrl: (remoteUrl: string) => string;
  onToggle: (key: string) => void;
  onOpenImage: (images: string[], index: number) => void;
  onOpenExternal: (url: string) => void;
  onImageLoad?: () => void;
}

const NEWS_CODE_RE = /news,(\d{6})/i;

export const FeedCard = React.memo(function FeedCard({
  item,
  color,
  open,
  isNew,
  isFocused,
  dense,
  kw,
  stockDict,
  stockRegex,
  imageUrl,
  onToggle,
  onOpenImage,
  onOpenExternal,
  onImageLoad,
}: FeedCardProps) {
  const kindMeta = KINDS[item.kind] ?? KINDS["发帖"];
  const { ctx, body } = useMemo(() => splitCtx(item), [item]);

  const hasQuoteImgs = Boolean(item.quote_images && item.quote_images.length > 0);
  const hasQuote = Boolean(item.quote_text || hasQuoteImgs);

  // 纯配图动态不重复显示占位文案
  const bodyText =
    item.images && item.images.length > 0 && (body === "(无正文)" || body === "(图片)")
      ? ""
      : body;

  const barCode = useMemo(() => {
    if (item.link) {
      const m = NEWS_CODE_RE.exec(item.link);
      if (m) return m[1];
    }
    if (item.bar && stockDict[item.bar]) return stockDict[item.bar];
    return "";
  }, [item.link, item.bar, stockDict]);

  const barUrl = barCode ? getStockQuoteUrl(barCode) : null;
  const inlineCtx = dense && !open;

  const cls = [
    "card",
    open && "open",
    isNew && "new",
    isFocused && "focus-pulse",
    item.kind === "追加" && "append",
  ]
    .filter(Boolean)
    .join(" ");

  const cardStyle = color ? ({ "--uc": color } as React.CSSProperties) : undefined;
  const pillStyle = {
    "--kbg": kindMeta.bg,
    "--kfg": kindMeta.fg,
  } as React.CSSProperties;

  const titleTip = !open
    ? `${item.name} [${item.kind}] ${item.bar && item.bar !== "—" ? `· ${item.bar}` : ""}: ${item.content || ""}${
        hasQuote
          ? `\n↳ 回复 ${item.quote_user || "股友"}：${item.quote_text || ""}${hasQuoteImgs ? " [图]" : ""}`
          : ""
      }`
    : undefined;

  const ctxEl = ctx ? (
    inlineCtx ? (
      <span className="ctx">
        {ctx.label !== "评论" ? `${ctx.label} ` : null}
        {ctx.title ? (
          <b>《{renderRichContent(ctx.title, kw, stockDict, stockRegex, onOpenExternal)}》</b>
        ) : null}
        {hasQuote ? (
          <span className="ctx-more">
            {" "}
            · 回复 {item.quote_user || "股友"}
            {hasQuoteImgs ? " [图]" : ""}
          </span>
        ) : null}
      </span>
    ) : (
      <div className="ctx">
        {ctx.label}
        {ctx.title ? (
          <b>《{renderRichContent(ctx.title, kw, stockDict, stockRegex, onOpenExternal)}》</b>
        ) : null}
        {hasQuote ? (
          <span className="ctx-more">
            · 回复 {item.quote_user || "股友"}
            {hasQuoteImgs ? " [图]" : ""}
          </span>
        ) : null}
      </div>
    )
  ) : null;

  const handleLinkClick = (url: string) => (e: React.MouseEvent<HTMLAnchorElement>) => {
    e.preventDefault();
    e.stopPropagation();
    onOpenExternal(url);
  };

  return (
    <div
      className={cls}
      style={cardStyle}
      tabIndex={0}
      data-key={item.key}
      title={titleTip}
      onClick={() => onToggle(item.key)}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onToggle(item.key);
        }
      }}
    >
      <div className="stripe" />
      <div className="body">
        <div className="head">
          <span className="uname">{highlightText(item.name, kw)}</span>
          <span className="pill" style={pillStyle}>
            {item.kind}
          </span>
          {item.bar &&
            item.bar !== "—" &&
            (barUrl ? (
              <a
                className="bar stock-bar-link"
                href={barUrl}
                title={`查看 ${item.bar} 行情`}
                onClick={handleLinkClick(barUrl)}
              >
                {highlightText(item.bar, kw)}
              </a>
            ) : (
              <span className="bar">{highlightText(item.bar, kw)}</span>
            ))}
          {inlineCtx && ctxEl}
          <time className="t" dateTime={item.time}>
            {formatTimeHM(item.time)}
          </time>
        </div>

        {!inlineCtx && ctxEl}

        {open && hasQuote && (
          <blockquote className="quote">
            <span className="qwho">{item.quote_user || "股友"}：</span>
            {item.quote_text
              ? renderRichContent(item.quote_text, kw, stockDict, stockRegex, onOpenExternal)
              : null}
            <ImageStrip
              images={item.quote_images}
              open={open}
              imageUrl={imageUrl}
              onOpen={onOpenImage}
              onImageLoad={onImageLoad}
            />
          </blockquote>
        )}

        {bodyText ? (
          <div className="txt">
            {renderRichContent(bodyText, kw, stockDict, stockRegex, onOpenExternal)}
          </div>
        ) : null}

        <ImageStrip
          images={item.images}
          open={open}
          imageUrl={imageUrl}
          onOpen={onOpenImage}
          onImageLoad={onImageLoad}
        />

        {open && (
          <div className="foot">
            {item.link && (
              <a href={item.link} onClick={handleLinkClick(item.link)}>
                打开原帖 ↗
              </a>
            )}
            {barUrl && (
              <a href={barUrl} onClick={handleLinkClick(barUrl)}>
                行情 ↗
              </a>
            )}
            <span>{item.time}</span>
            <span>{item.key}</span>
          </div>
        )}
      </div>
    </div>
  );
});
