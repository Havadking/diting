// 「我的评论」视图（同步进度、回复对象筛选、关键词检索、游标分页）

import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { DitingTransport } from "../api/transport";
import type {
  MyRepliesResp,
  MyReplyEntry,
  MyReplyRange,
  MyReplyTarget,
  MySyncReq,
  MySyncState,
  UserConfig,
} from "../types/domain";
import { formatTimeHM, highlightText, todayStr, weekdayOf } from "../utils/content";
import { renderRichContent } from "../utils/stock";
import { Icons } from "./Icons";

const MY_PAGE = 50;

/** 从粘贴的 UID 或个人主页 URL 中提取数字 UID */
function pickUid(raw: string): string {
  const matches = String(raw || "").match(/\d{6,}/g);
  if (matches && matches.length > 0) {
    return matches.sort((a, b) => b.length - a.length)[0];
  }
  return String(raw || "").trim();
}

function targetNameOf(t: MyReplyTarget): string {
  return (t.user ?? t.name ?? "").trim();
}

function earliestOf(range?: MyReplyRange | null): string {
  if (!range) return "";
  if (Array.isArray(range)) return range[0] || "";
  return range.earliest || "";
}

interface MyReplyCardProps {
  item: MyReplyEntry;
  kw: string;
  onOpenUser: (user: string, uid?: string) => void;
  stockDict: Readonly<Record<string, string>>;
  stockRegex: RegExp | null;
  onOpenExternal: (url: string) => void;
}

const MyReplyCard = React.memo(function MyReplyCard({
  item,
  kw,
  onOpenUser,
  stockDict,
  stockRegex,
  onOpenExternal,
}: MyReplyCardProps) {
  const target = item.to_user || item.post_user;
  const targetUid = item.to_user ? item.to_user_id : item.post_user_id;

  return (
    <article className="mcard">
      <div className="mhead">
        {item.to_user ? (
          <span className="mto">
            回复{" "}
            <button
              type="button"
              className="tuser"
              title={`打开 ${item.to_user} 个人主页`}
              onClick={() => onOpenUser(item.to_user, item.to_user_id)}
            >
              @{highlightText(item.to_user, kw)}
            </button>
          </span>
        ) : (
          <span className="mto">
            评论
            {target ? (
              <>
                {" "}
                <button
                  type="button"
                  className="tuser"
                  title={`打开 ${target} 个人主页`}
                  onClick={() => onOpenUser(target, targetUid)}
                >
                  @{highlightText(target, kw)}
                </button>{" "}
                的帖子
              </>
            ) : (
              "帖子"
            )}
          </span>
        )}
        {item.bar && <span className="bar">{highlightText(item.bar, kw)}</span>}
        <time className="t" dateTime={item.time} title={item.time}>
          {formatTimeHM(item.time)}
        </time>
      </div>

      {item.to_text && (
        <blockquote className="quote">
          <span className="qwho">{item.to_user}：</span>
          {renderRichContent(item.to_text, kw, stockDict, stockRegex, onOpenExternal)}
        </blockquote>
      )}

      <div className="mtxt">
        {renderRichContent(item.content || "(无正文)", kw, stockDict, stockRegex, onOpenExternal)}
      </div>

      <div className="mfoot">
        {item.post_title && (
          <span className="ptitle" title={item.post_title}>
            《{highlightText(item.post_title, kw)}》
          </span>
        )}
        {item.to_user && item.post_user && (
          <span>
            帖主{" "}
            <button
              type="button"
              className="tuser-inline"
              title={`打开 ${item.post_user} 个人主页`}
              onClick={() => onOpenUser(item.post_user, item.post_user_id)}
            >
              {highlightText(item.post_user, kw)}
            </button>
          </span>
        )}
        {item.link && (
          <a
            href={item.link}
            onClick={(e) => {
              e.preventDefault();
              onOpenExternal(item.link);
            }}
          >
            打开原帖 ↗
          </a>
        )}
      </div>
    </article>
  );
});

export interface MineViewProps {
  transport: DitingTransport;
  users: UserConfig[];
  syncEvent: MySyncState | null;
  toast: (text: string, kind?: "info" | "error") => void;
  stockDict: Readonly<Record<string, string>>;
  stockRegex: RegExp | null;
  onOpenExternal: (url: string) => void;
}

export function MineView({
  transport,
  users,
  syncEvent,
  toast,
  stockDict,
  stockRegex,
  onOpenExternal,
}: MineViewProps) {
  const [data, setData] = useState<MyRepliesResp | null>(null);
  const [items, setItems] = useState<MyReplyEntry[]>([]);
  const [hasMore, setHasMore] = useState(false);
  const [sync, setSync] = useState<MySyncState | null>(null);
  const [query, setQuery] = useState("");
  const [debouncedQ, setDebouncedQ] = useState("");
  const [toFilter, setToFilter] = useState("");
  const [moreBusy, setMoreBusy] = useState(false);
  const [uidInput, setUidInput] = useState("");
  const [editUid, setEditUid] = useState(false);
  const [allTargets, setAllTargets] = useState(false);

  const seqRef = useRef(0);
  const gotEventRef = useRef(false);
  const lastPageRef = useRef(-1);
  const itemsLenRef = useRef(0);
  itemsLenRef.current = items.length;
  const scrollRef = useRef<HTMLDivElement>(null);

  const load = useCallback(
    async (cursor?: MyReplyEntry) => {
      const mySeq = ++seqRef.current;
      const resp = await transport.queryMyReplies({
        q: debouncedQ || undefined,
        to: toFilter || undefined,
        before: cursor?.time,
        before_key: cursor?.key,
        limit: MY_PAGE,
      });
      if (mySeq !== seqRef.current) return;
      if (!gotEventRef.current && resp.sync) {
        setSync(resp.sync);
      }
      setHasMore(Boolean(resp.has_more));
      if (cursor) {
        setItems((prev) => prev.concat(resp.items || []));
      } else {
        setItems(resp.items || []);
        setData(resp);
      }
    },
    [transport, debouncedQ, toFilter],
  );

  useEffect(() => {
    const t = setTimeout(() => setDebouncedQ(query.trim()), 300);
    return () => clearTimeout(t);
  }, [query]);

  useEffect(() => {
    load().catch((e) => toast(`读取失败：${(e as Error).message}`, "error"));
  }, [load, toast]);

  useEffect(() => {
    if (!syncEvent) return;
    gotEventRef.current = true;
    setSync(syncEvent);
    if (!syncEvent.running || syncEvent.page !== lastPageRef.current) {
      lastPageRef.current = syncEvent.page;
      if (!syncEvent.running || itemsLenRef.current <= MY_PAGE) {
        load().catch(() => {});
      }
    }
  }, [syncEvent, load]);

  const startSync = async (opts?: MySyncReq) => {
    try {
      const resp = await transport.syncMyReplies(opts);
      if (resp.sync) setSync(resp.sync);
      if (opts?.uid) {
        setEditUid(false);
        setToFilter("");
        setQuery("");
        void load().catch(() => {});
      }
    } catch (e) {
      toast((e as Error).message, "error");
    }
  };

  const handleSubmitUid = () => {
    const uid = pickUid(uidInput);
    if (!/^\d+$/.test(uid)) {
      toast("请输入有效数字 UID", "error");
      return;
    }
    void startSync({ uid });
  };

  const handleLoadMore = useCallback(async () => {
    const last = items[items.length - 1];
    if (!last || moreBusy || !hasMore) return;
    setMoreBusy(true);
    try {
      await load(last);
    } catch (e) {
      toast(`加载失败：${(e as Error).message}`, "error");
    } finally {
      setMoreBusy(false);
    }
  }, [items, moreBusy, hasMore, load, toast]);

  // 滚近底部自动加载更早评论
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const onScroll = () => {
      if (el.scrollHeight - el.scrollTop - el.clientHeight < 160) {
        void handleLoadMore();
      }
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => el.removeEventListener("scroll", onScroll);
  }, [handleLoadMore]);

  const dateGroups = useMemo(() => {
    const out: Array<[string, MyReplyEntry[]]> = [];
    for (const it of items) {
      const d = it.time?.slice(0, 10) || "未知日期";
      if (!out.length || out[out.length - 1][0] !== d) {
        out.push([d, []]);
      }
      out[out.length - 1][1].push(it);
    }
    return out;
  }, [items]);

  const normalizedTargets = useMemo(() => {
    const raw = data?.targets || [];
    return raw
      .map((t) => ({ name: targetNameOf(t), count: t.count, uid: (t.uid || "").trim() }))
      .filter((t) => t.name.length > 0);
  }, [data?.targets]);

  const uidByName = useMemo(() => {
    const map = new Map<string, string>();
    for (const u of users) {
      if (u.source === "guba" && u.name && /^\d+$/.test(u.uid)) {
        map.set(u.name.trim(), u.uid.trim());
      }
    }
    for (const t of normalizedTargets) {
      if (t.uid && /^\d+$/.test(t.uid)) {
        map.set(t.name, t.uid);
      }
    }
    for (const it of items) {
      if (it.to_user && it.to_user_id && /^\d+$/.test(it.to_user_id)) {
        map.set(it.to_user.trim(), it.to_user_id.trim());
      }
      if (it.post_user && it.post_user_id && /^\d+$/.test(it.post_user_id)) {
        map.set(it.post_user.trim(), it.post_user_id.trim());
      }
    }
    return map;
  }, [users, normalizedTargets, items]);

  const openUserProfile = useCallback(
    (name: string, explicitUid?: string) => {
      const cleanExplicit = (explicitUid || "").trim();
      const uid =
        cleanExplicit && /^\d+$/.test(cleanExplicit)
          ? cleanExplicit
          : uidByName.get(name.trim()) || "";
      if (!uid) {
        toast("暂无该用户主页 ID，请点「全量同步」补齐", "info");
        return;
      }
      onOpenExternal(`https://i.eastmoney.com/${uid}`);
    },
    [uidByName, onOpenExternal, toast],
  );

  if (!data) {
    return (
      <div className="subview-scroll">
        <div className="mine">
          <p className="empty">加载中…</p>
        </div>
      </div>
    );
  }

  const running = Boolean(sync?.running);
  const meta = data.meta;
  const earliest = earliestOf(data.range);
  const today = todayStr();

  if (!data.uid || editUid) {
    return (
      <div className="subview-scroll">
        <div className="mine">
          <div className="mine-setup">
            <h3>{data.uid ? "更换 UID" : "设置 UID"}</h3>
            <div className="add-form">
              <input
                className="input-text uid-input"
                placeholder="数字 UID 或主页链接"
                value={uidInput}
                autoFocus
                onChange={(e) => setUidInput(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && handleSubmitUid()}
              />
              <button
                type="button"
                className="btn primary"
                disabled={running}
                onClick={handleSubmitUid}
              >
                保存并同步
              </button>
              {data.uid && (
                <button
                  type="button"
                  className="btn quiet"
                  onClick={() => setEditUid(false)}
                >
                  取消
                </button>
              )}
            </div>
          </div>
        </div>
      </div>
    );
  }

  const shownTargets = allTargets ? normalizedTargets : normalizedTargets.slice(0, 12);
  const filtering = Boolean(debouncedQ || toFilter);

  return (
    <div className="subview-scroll" ref={scrollRef}>
      <div className="mine">
        <div className="mine-head">
          <div className="who">
            <h2>我的评论</h2>
            {meta?.nickname && <span className="nick">{meta.nickname}</span>}
            <button
              type="button"
              className="uid"
              title="更换 UID"
              onClick={() => {
                setUidInput(data.uid);
                setEditUid(true);
              }}
            >
              UID {data.uid}
            </button>
          </div>

          <span className="spacer" />

          {running ? (
            <button
              type="button"
              className="btn"
              onClick={() => void startSync({ cancel: true })}
            >
              {Icons.pause}
              <span className="lbl">停止同步</span>
            </button>
          ) : (
            <>
              <button
                type="button"
                className="btn quiet"
                onClick={() => {
                  if (window.confirm("从第 1 页全量重新同步？")) {
                    void startSync({ full: true });
                  }
                }}
              >
                全量同步
              </button>
              <button
                type="button"
                className="btn primary"
                onClick={() => void startSync({})}
              >
                {Icons.down}
                <span className="lbl">{data.total ? "同步最新" : "开始同步"}</span>
              </button>
            </>
          )}
        </div>

        <div className="sum-meta">
          <span>
            共 <b>{(data.total || 0).toLocaleString()}</b> 条
          </span>
          {earliest && (
            <span>
              最早 <b>{earliest.slice(0, 10)}</b>
            </span>
          )}
          {meta?.last_sync && (
            <span>
              上次同步 <b>{meta.last_sync.slice(5, 16)}</b>
            </span>
          )}
          {(data.total || 0) > 0 && !meta?.complete && !running && (
            <span className="warn">未翻完历史</span>
          )}
        </div>

        {sync?.text && (
          <div
            className={`mine-sync${sync.error ? " err" : ""}${running ? " on" : ""}`}
          >
            {running && <i />}
            <span>{sync.text}</span>
          </div>
        )}

        <div className="mine-filter">
          <div className="search-wrap">
            <span className="search-icon">{Icons.search}</span>
            <input
              className="search-input"
              placeholder="搜索评论..."
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") setQuery("");
              }}
            />
            {query && (
              <button
                type="button"
                className="search-clear"
                title="清空"
                onClick={() => setQuery("")}
              >
                {Icons.x}
              </button>
            )}
          </div>

          {normalizedTargets.length > 0 && (
            <div className="targets">
              <span className="tl">回复对象</span>
              <button
                type="button"
                className={`chip${!toFilter ? " on" : ""}`}
                onClick={() => setToFilter("")}
              >
                <span>全部</span>
              </button>
              {toFilter && !shownTargets.some((t) => t.name === toFilter) && (
                <button
                  type="button"
                  className="chip on"
                  onClick={() => setToFilter("")}
                >
                  <span>{toFilter}</span>
                </button>
              )}
              {shownTargets.map((t) => (
                <span
                  key={t.name}
                  className={`chip chip-split${toFilter === t.name ? " on" : ""}`}
                >
                  <button
                    type="button"
                    className="chip-main"
                    onClick={() => setToFilter((v) => (v === t.name ? "" : t.name))}
                  >
                    <span>{t.name}</span>
                    <em>{t.count}</em>
                  </button>
                  <button
                    type="button"
                    className="chip-ext"
                    title={`打开 ${t.name} 个人主页`}
                    aria-label={`打开 ${t.name} 个人主页`}
                    onClick={() => openUserProfile(t.name, t.uid)}
                  >
                    ↗
                  </button>
                </span>
              ))}
              {normalizedTargets.length > 12 && (
                <button
                  type="button"
                  className="link"
                  onClick={() => setAllTargets((v) => !v)}
                >
                  {allTargets ? "收起" : `更多 ${normalizedTargets.length - 12}`}
                </button>
              )}
            </div>
          )}
        </div>

        {filtering && (
          <div className="sum-meta">
            <span>
              匹配 <b>{(data.matched ?? items.length).toLocaleString()}</b> 条
            </span>
            {toFilter && (
              <button
                type="button"
                className="link"
                onClick={() => openUserProfile(toFilter)}
              >
                打开 {toFilter} 主页 ↗
              </button>
            )}
            <button
              type="button"
              className="link"
              onClick={() => {
                setQuery("");
                setToFilter("");
              }}
            >
              清除筛选
            </button>
          </div>
        )}

        {dateGroups.map(([d, list]) => (
          <section key={d}>
            <div className="dhead">
              <span className="d">{d === today ? "今天" : d}</span>
              <span className="wk">{weekdayOf(d)}</span>
              <span className="n">{list.length}</span>
              <span className="rule" />
            </div>
            <div className="mcards">
              {list.map((it) => (
                <MyReplyCard
                  key={it.key}
                  item={it}
                  kw={debouncedQ}
                  onOpenUser={openUserProfile}
                  stockDict={stockDict}
                  stockRegex={stockRegex}
                  onOpenExternal={onOpenExternal}
                />
              ))}
            </div>
          </section>
        ))}

        {hasMore && (
          <div className="older">
            <button
              type="button"
              className="btn quiet"
              disabled={moreBusy}
              onClick={() => void handleLoadMore()}
            >
              {moreBusy ? "加载中…" : "加载更早"}
            </button>
          </div>
        )}

        {!items.length && (
          <p className="empty">
            {filtering ? "无匹配结果" : running ? "同步中…" : "暂无评论"}
          </p>
        )}
      </div>
    </div>
  );
}
