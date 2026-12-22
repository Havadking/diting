// 左侧分组/用户列表、动态类型开关与底部计数

import React, { useMemo } from "react";
import { FILTER_KINDS, KINDS, UNGROUPED } from "../store/feedStore";
import type { AppConfig, FilterState, GroupConfig, UserConfig } from "../types/domain";
import { userInitial } from "../utils/content";
import { Icons } from "./Icons";

export interface SideBarProps {
  users: UserConfig[];
  groups: GroupConfig[];
  config: AppConfig;
  filter: FilterState;
  groupFold: Set<string>;
  todayCounts: Record<string, number>;
  todayAllCount: number;
  totalCount: number;
  loadedCount: number;
  shownCount: number;
  filtering: boolean;
  onSelectAll: () => void;
  onSelectUser: (name: string) => void;
  onSelectGroup: (groupName: string) => void;
  onToggleGroupFold: (groupName: string) => void;
  onToggleKind: (kind: string) => void;
}

interface SideGroupBucket {
  name: string;
  color: string | null;
  users: UserConfig[];
  ungrouped?: boolean;
}

export const SideBar = React.memo(function SideBar({
  users,
  groups,
  config,
  filter,
  groupFold,
  todayCounts,
  todayAllCount,
  totalCount,
  loadedCount,
  shownCount,
  filtering,
  onSelectAll,
  onSelectUser,
  onSelectGroup,
  onToggleGroupFold,
  onToggleKind,
}: SideBarProps) {
  const sideGroups = useMemo<SideGroupBucket[] | null>(() => {
    if (!groups.length) return null;
    const buckets = new Map<string, SideGroupBucket>(
      groups.map((g) => [g.name, { name: g.name, color: g.color, users: [] }]),
    );
    const rest: UserConfig[] = [];
    for (const u of users) {
      if (u.group && buckets.has(u.group)) {
        buckets.get(u.group)!.users.push(u);
      } else {
        rest.push(u);
      }
    }
    const out = [...buckets.values()];
    if (rest.length > 0) {
      out.push({ name: UNGROUPED, color: null, users: rest, ungrouped: true });
    }
    return out;
  }, [groups, users]);

  const renderUserRow = (u: UserConfig, nested: boolean) => {
    const cnt = todayCounts[u.name] || 0;
    const active = filter.user === u.name;
    const cls = ["urow", active && "on", nested && "nested", u.hidden && "hid"]
      .filter(Boolean)
      .join(" ");

    return (
      <button
        key={`${u.source}:${u.uid}:${u.name}`}
        className={cls}
        title={`${u.name}（今日 ${cnt} 条）`}
        onClick={() => onSelectUser(u.name)}
      >
        <span
          className={`sw${!u.color ? " default-bg" : ""}`}
          style={{ background: u.color || "var(--line-strong)" }}
        >
          {userInitial(u.name)}
        </span>
        <span className="nm">
          <span>{u.name}</span>
          {u.priority === "high" && <span className="tag-mini prio-high">高</span>}
          {u.priority === "low" && <span className="tag-mini prio-low">低</span>}
          {u.hidden ? Icons.eyeOff : u.mute ? Icons.mute : null}
          {u.tts && !u.mute && !u.hidden && <span className="tag-mini">语音</span>}
          {u.check_appends && <span className="tag-mini">追加</span>}
        </span>
        <span className="cnt">{cnt}</span>
      </button>
    );
  };

  return (
    <nav className="side" aria-label="筛选栏">
      <div>
        <h4>监控用户</h4>
        <div className="ulist">
          <button
            className={`urow${!filter.user && !filter.group ? " on" : ""}`}
            title="全部用户"
            onClick={onSelectAll}
          >
            <span className="sw all" style={{ background: "var(--line-strong)" }}>
              全
            </span>
            <span className="nm">
              <span>全部</span>
            </span>
            <span className="cnt">{todayAllCount}</span>
          </button>

          {!sideGroups && users.map((u) => renderUserRow(u, false))}

          {sideGroups &&
            sideGroups.map((g) => {
              const cnt = g.users.reduce(
                (acc, u) => acc + (u.hidden ? 0 : todayCounts[u.name] || 0),
                0,
              );
              const folded = groupFold.has(g.name);
              const active = filter.group === g.name;
              const style = g.color ? ({ "--gc": g.color } as React.CSSProperties) : undefined;

              return (
                <div
                  key={`g:${g.name}`}
                  className={`ugroup${folded ? " folded" : ""}${g.ungrouped ? " ungrouped" : ""}`}
                >
                  <div className={`grow${active ? " on" : ""}`} style={style}>
                    <button
                      className="gfold"
                      title={folded ? "展开" : "收起"}
                      onClick={() => onToggleGroupFold(g.name)}
                    >
                      <span className={`chev${folded ? " closed" : ""}`}>{Icons.chev}</span>
                    </button>
                    <button
                      className="gmain"
                      title={`${g.ungrouped ? "未分组" : g.name}（今日 ${cnt} 条）`}
                      onClick={() => onSelectGroup(g.name)}
                    >
                      <span className="gsw">{g.ungrouped ? "·" : userInitial(g.name)}</span>
                      <span className="nm">
                        <span>{g.ungrouped ? "未分组" : g.name}</span>
                        <span className="gn">{g.users.length}</span>
                      </span>
                      <span className="cnt">{cnt}</span>
                    </button>
                  </div>
                  {!folded && g.users.map((u) => renderUserRow(u, true))}
                  {!folded && !g.users.length && <p className="gempty">暂无成员</p>}
                </div>
              );
            })}
        </div>
      </div>

      <div className="divider" />

      <div>
        <h4>动态类型</h4>
        <div className="kinds">
          {FILTER_KINDS.map((k) => {
            const off = filter.kindOff.has(k);
            const meta = KINDS[k];
            const style = {
              "--c": meta.fg,
              "--kbg": meta.bg,
            } as React.CSSProperties;
            return (
              <button
                key={k}
                className={`chip ${off ? "off" : "on"}`}
                style={style}
                title={k}
                onClick={() => onToggleKind(k)}
              >
                <i />
                <span>{k}</span>
              </button>
            );
          })}
        </div>
      </div>

      <div className="side-foot">
        轮询 <b>{config.poll_interval_seconds || "—"}s</b> · 追加{" "}
        <b>{config.append_check_interval_seconds || "—"}s</b>
        <br />
        已载 <b>{loadedCount.toLocaleString()}</b>
        {totalCount > loadedCount ? (
          <>
            {" "}
            / 库 <b>{totalCount.toLocaleString()}</b>
          </>
        ) : null}
        {filtering ? (
          <>
            {" "}
            · 显示 <b>{shownCount.toLocaleString()}</b>
          </>
        ) : null}
      </div>
    </nav>
  );
});
