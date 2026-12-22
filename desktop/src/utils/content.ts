// 正文上下文拆分、搜索关键词高亮、日期与星期格式化工具

import React, { type ReactNode } from "react";
import type { MessageEntry } from "../types/domain";

const WEEK_NAMES = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"] as const;

export interface ParsedContext {
  label: string;
  title: string;
}

export interface SplitContentResult {
  ctx: ParsedContext | null;
  body: string;
}

// 兼容后端拼入的上下文前缀：[评论《xx》] / [转发自 某人《xx》] / [转推自 某人]
const CTX_RE = /^\[(评论|转发自|转推自)\s*([^《\]]*?)\s*(?:《([\s\S]*?)》)?\]\s*([\s\S]*)$/;

export function splitCtx(item: Pick<MessageEntry, "content">): SplitContentResult {
  const raw = item.content || "";
  const m = CTX_RE.exec(raw);
  if (!m) return { ctx: null, body: raw };
  const [, verb, who, title, body] = m;
  const label = verb === "评论" ? "评论" : verb + (who ? " " + who : "");
  return {
    ctx: { label, title: title || "" },
    body: body || "",
  };
}

/** 将文本中的搜索关键词高亮为 <mark class="kw"> */
export function highlightText(text: string, kw: string): ReactNode {
  if (!kw || !text) return text;
  const str = String(text);
  const escaped = kw.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const parts = str.split(new RegExp(`(${escaped})`, "gi"));
  if (parts.length <= 1) return str;
  const kwLower = kw.toLowerCase();
  return parts.map((part, idx) =>
    part.toLowerCase() === kwLower
      ? React.createElement("mark", { className: "kw", key: idx }, part)
      : part,
  );
}

/** 返回本地当前日期 YYYY-MM-DD */
export function todayStr(): string {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** 返回 YYYY-MM-DD 对应的中文星期 */
export function weekdayOf(dateStr: string): string {
  if (!dateStr || dateStr.length < 10) return "";
  const d = new Date(`${dateStr.slice(0, 10)}T00:00:00`);
  if (Number.isNaN(d.getTime())) return "";
  return WEEK_NAMES[d.getDay()] ?? "";
}

/** 提取 "YYYY-MM-DD HH:MM:SS" 中的 "HH:MM" */
export function formatTimeHM(timeStr: string): string {
  if (!timeStr) return "";
  return timeStr.length >= 16 ? timeStr.slice(11, 16) : timeStr;
}

/** 当前本地 HH:MM 字符串 */
export function nowTimeHM(): string {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** 提取用户名首字用于窄轨头像 */
export function userInitial(name: string): string {
  if (!name) return "?";
  const clean = String(name)
    .trim()
    .replace(/^[@#\s]+/, "");
  const chars = Array.from(clean);
  return (chars[0] || "?").toUpperCase();
}
