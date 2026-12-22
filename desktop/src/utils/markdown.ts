// 零依赖轻量安全 Markdown 渲染器（纯 React 节点输出，彻底免疫原始 HTML 注入）

import React, { type ReactNode } from "react";

const INLINE_RE = /(`[^`\n]+`|\*\*[^*\n]+\*\*|\*[^*\n]+\*)/g;

function renderInline(text: string, keyPrefix: string): ReactNode {
  if (!text) return null;
  const parts: ReactNode[] = [];
  let last = 0;
  let match: RegExpExecArray | null;
  INLINE_RE.lastIndex = 0;
  let idx = 0;

  while ((match = INLINE_RE.exec(text)) !== null) {
    if (match.index > last) {
      parts.push(text.slice(last, match.index));
    }
    const token = match[0];
    if (token.startsWith("`") && token.endsWith("`")) {
      parts.push(
        React.createElement("code", { key: `${keyPrefix}-c${idx++}` }, token.slice(1, -1)),
      );
    } else if (token.startsWith("**") && token.endsWith("**")) {
      parts.push(
        React.createElement("strong", { key: `${keyPrefix}-b${idx++}` }, token.slice(2, -2)),
      );
    } else if (token.startsWith("*") && token.endsWith("*")) {
      parts.push(
        React.createElement("em", { key: `${keyPrefix}-i${idx++}` }, token.slice(1, -1)),
      );
    } else {
      parts.push(token);
    }
    last = INLINE_RE.lastIndex;
  }

  if (last < text.length) {
    parts.push(text.slice(last));
  }
  return parts.length === 1 ? parts[0] : parts;
}

function splitTableRow(line: string): string[] {
  const trimmed = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  return trimmed.split("|").map((cell) => cell.trim());
}

function isTableSeparator(line: string): boolean {
  const trimmed = line.trim();
  if (!trimmed.includes("-")) return false;
  return /^\|?[\s:|-]+\|?$/.test(trimmed);
}

/** 将 AI 日报 Markdown 文本转为安全 React 元素数组 */
export function renderMarkdown(md: string): ReactNode[] {
  const lines = (md || "").replace(/\r\n/g, "\n").split("\n");
  const blocks: ReactNode[] = [];
  let i = 0;
  let blockKey = 0;

  while (i < lines.length) {
    const raw = lines[i];
    const trimmed = raw.trim();

    if (!trimmed) {
      i += 1;
      continue;
    }

    // 围栏代码块
    if (trimmed.startsWith("```")) {
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length && !lines[i].trim().startsWith("```")) {
        codeLines.push(lines[i]);
        i += 1;
      }
      if (i < lines.length) i += 1;
      blocks.push(
        React.createElement(
          "pre",
          { key: `md-${blockKey++}` },
          React.createElement("code", null, codeLines.join("\n")),
        ),
      );
      continue;
    }

    // 分隔线
    if (/^(-{3,}|\*{3,}|_{3,})$/.test(trimmed)) {
      blocks.push(React.createElement("hr", { key: `md-${blockKey++}` }));
      i += 1;
      continue;
    }

    // 标题
    const heading = /^(#{1,3})\s+(.+)$/.exec(trimmed);
    if (heading) {
      const tag = heading[1].length === 1 ? "h1" : heading[1].length === 2 ? "h2" : "h3";
      const k = `md-${blockKey++}`;
      blocks.push(React.createElement(tag, { key: k }, renderInline(heading[2].trim(), k)));
      i += 1;
      continue;
    }

    // Markdown 表格
    if (
      trimmed.includes("|") &&
      i + 1 < lines.length &&
      isTableSeparator(lines[i + 1])
    ) {
      const headers = splitTableRow(raw);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].trim().includes("|") && lines[i].trim() !== "") {
        rows.push(splitTableRow(lines[i]));
        i += 1;
      }
      const tk = `md-${blockKey++}`;
      blocks.push(
        React.createElement(
          "table",
          { key: tk },
          React.createElement(
            "thead",
            null,
            React.createElement(
              "tr",
              null,
              headers.map((h, ci) =>
                React.createElement("th", { key: `${tk}-h${ci}` }, renderInline(h, `${tk}-h${ci}`)),
              ),
            ),
          ),
          React.createElement(
            "tbody",
            null,
            rows.map((r, ri) =>
              React.createElement(
                "tr",
                { key: `${tk}-r${ri}` },
                headers.map((_, ci) =>
                  React.createElement(
                    "td",
                    { key: `${tk}-r${ri}-c${ci}` },
                    renderInline(r[ci] ?? "", `${tk}-r${ri}-c${ci}`),
                  ),
                ),
              ),
            ),
          ),
        ),
      );
      continue;
    }

    // 引用块
    if (trimmed.startsWith(">")) {
      const qLines: string[] = [];
      while (i < lines.length && lines[i].trim().startsWith(">")) {
        qLines.push(lines[i].trim().replace(/^>\s?/, ""));
        i += 1;
      }
      const qk = `md-${blockKey++}`;
      blocks.push(
        React.createElement(
          "blockquote",
          { key: qk },
          qLines.map((ql, qi) =>
            React.createElement("p", { key: `${qk}-${qi}` }, renderInline(ql, `${qk}-${qi}`)),
          ),
        ),
      );
      continue;
    }

    // 无序列表
    if (/^[-*+]\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^[-*+]\s+/.test(lines[i].trim())) {
        items.push(lines[i].trim().replace(/^[-*+]\s+/, ""));
        i += 1;
      }
      const lk = `md-${blockKey++}`;
      blocks.push(
        React.createElement(
          "ul",
          { key: lk },
          items.map((item, li) =>
            React.createElement("li", { key: `${lk}-${li}` }, renderInline(item, `${lk}-${li}`)),
          ),
        ),
      );
      continue;
    }

    // 有序列表
    if (/^\d+\.\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^\d+\.\s+/.test(lines[i].trim())) {
        items.push(lines[i].trim().replace(/^\d+\.\s+/, ""));
        i += 1;
      }
      const lk = `md-${blockKey++}`;
      blocks.push(
        React.createElement(
          "ol",
          { key: lk },
          items.map((item, li) =>
            React.createElement("li", { key: `${lk}-${li}` }, renderInline(item, `${lk}-${li}`)),
          ),
        ),
      );
      continue;
    }

    // 普通段落（合并连续非空普通行，保留行内换行）
    const pLines: string[] = [];
    while (i < lines.length) {
      const cur = lines[i].trim();
      if (
        !cur ||
        cur.startsWith("```") ||
        cur.startsWith(">") ||
        /^#{1,3}\s+/.test(cur) ||
        /^[-*+]\s+/.test(cur) ||
        /^\d+\.\s+/.test(cur) ||
        /^(-{3,}|\*{3,}|_{3,})$/.test(cur)
      ) {
        break;
      }
      if (cur.includes("|") && i + 1 < lines.length && isTableSeparator(lines[i + 1])) {
        break;
      }
      pLines.push(cur);
      i += 1;
    }
    const pk = `md-${blockKey++}`;
    const children: ReactNode[] = [];
    pLines.forEach((pl, pi) => {
      if (pi > 0) children.push(React.createElement("br", { key: `${pk}-br${pi}` }));
      children.push(renderInline(pl, `${pk}-${pi}`));
    });
    blocks.push(React.createElement("p", { key: pk }, children));
  }

  return blocks;
}
