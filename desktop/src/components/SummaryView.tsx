// AI 日报视图与 AI 接口设置抽屉

import React, { useEffect, useMemo, useRef, useState } from "react";
import type { DitingTransport } from "../api/transport";
import type {
  AiProfileInput,
  AiProfileView,
  SummaryRecord,
  UserConfig,
} from "../types/domain";
import { todayStr } from "../utils/content";
import { renderMarkdown } from "../utils/markdown";
import { Icons } from "./Icons";

function fmtElapsed(sec: number): string {
  return sec < 60 ? `${sec}s` : `${Math.floor(sec / 60)}:${String(sec % 60).padStart(2, "0")}`;
}

function shiftDate(dateStr: string, deltaDays: number): string {
  const d = new Date(`${dateStr}T00:00:00`);
  d.setDate(d.getDate() + deltaDays);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

interface EditableProfile extends AiProfileView {
  api_key: string;
}

interface AiSettingsState {
  active: string;
  prompt: string;
  defaultPrompt: string;
  profiles: EditableProfile[];
}

interface AiDrawerProps {
  transport: DitingTransport;
  onClose: () => void;
  onSaved: () => void;
  toast: (text: string, kind?: "info" | "error") => void;
}

function AiDrawer({ transport, onClose, onSaved, toast }: AiDrawerProps) {
  const [cfg, setCfg] = useState<AiSettingsState | null>(null);
  const [saving, setSaving] = useState(false);
  const [testingId, setTestingId] = useState<string | null>(null);

  useEffect(() => {
    transport
      .getAiSettings()
      .then((d) => {
        setCfg({
          active: d.active || "",
          prompt: d.prompt || "",
          defaultPrompt: d.default_prompt || "",
          profiles: (d.profiles || []).map((p) => ({ ...p, api_key: "" })),
        });
      })
      .catch((e) => toast(`读取失败：${(e as Error).message}`, "error"));
  }, [transport, toast]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

  const updProfile = (index: number, patch: Partial<EditableProfile>) => {
    setCfg((c) =>
      c
        ? {
            ...c,
            profiles: c.profiles.map((p, i) => (i === index ? { ...p, ...patch } : p)),
          }
        : c,
    );
  };

  const addProfile = () => {
    setCfg((c) => {
      if (!c) return c;
      const id = `p${Date.now().toString(36)}`;
      return {
        ...c,
        active: c.active || id,
        profiles: [
          ...c.profiles,
          {
            id,
            name: "DeepSeek",
            base_url: "https://api.deepseek.com",
            model: "deepseek-chat",
            thinking: "",
            key_hint: "",
            has_key: false,
            api_key: "",
          },
        ],
      };
    });
  };

  const delProfile = (index: number) => {
    setCfg((c) => {
      if (!c) return c;
      const profiles = c.profiles.filter((_, i) => i !== index);
      const active = profiles.some((p) => p.id === c.active)
        ? c.active
        : profiles[0]?.id || "";
      return { ...c, profiles, active };
    });
  };

  const toInput = (p: EditableProfile): AiProfileInput => ({
    id: p.id,
    name: p.name.trim(),
    base_url: p.base_url.trim(),
    model: p.model.trim(),
    thinking: p.thinking || "",
    api_key: p.api_key ? p.api_key.trim() : undefined,
  });

  const handleTest = async (p: EditableProfile) => {
    setTestingId(p.id);
    try {
      const resp = await transport.testAiConnection(toInput(p));
      toast(`连接成功：${(resp.reply || "").slice(0, 32)}`);
    } catch (e) {
      toast(`连接失败：${(e as Error).message}`, "error");
    } finally {
      setTestingId(null);
    }
  };

  const handleSave = async () => {
    if (!cfg) return;
    setSaving(true);
    try {
      await transport.saveAiSettings({
        active: cfg.active,
        prompt: cfg.prompt,
        profiles: cfg.profiles.map(toInput),
      });
      toast("AI 设置已保存");
      onSaved();
      onClose();
    } catch (e) {
      toast(`保存失败：${(e as Error).message}`, "error");
    } finally {
      setSaving(false);
    }
  };

  return (
    <>
      <div className="scrim" onClick={onClose} />
      <aside className="drawer" role="dialog" aria-modal="true" aria-label="AI 设置">
        <header>
          <h3>AI 设置</h3>
          <span className="spacer" />
          <button type="button" className="btn quiet" onClick={onClose}>
            关闭
          </button>
        </header>

        {!cfg ? (
          <div className="drawer-body">
            <p className="empty">加载中…</p>
          </div>
        ) : (
          <>
            <div className="drawer-body">
              {cfg.profiles.map((p, idx) => (
                <div key={p.id} className={`ai-prof${cfg.active === p.id ? " on" : ""}`}>
                  <div className="head">
                    <label className="radio">
                      <input
                        type="radio"
                        name="ai-active"
                        checked={cfg.active === p.id}
                        onChange={() => setCfg((c) => (c ? { ...c, active: p.id } : c))}
                      />
                      当前使用
                    </label>
                    <input
                      className="input-text"
                      style={{ width: 140 }}
                      placeholder="名称"
                      value={p.name}
                      onChange={(e) => updProfile(idx, { name: e.target.value })}
                    />
                    <span className="spacer" />
                    {p.has_key && !p.api_key && (
                      <span className="hint">{p.key_hint || "已配置"}</span>
                    )}
                  </div>

                  <div className="row">
                    <label>接口地址</label>
                    <input
                      className="input-text mono"
                      placeholder="https://api.deepseek.com"
                      value={p.base_url}
                      onChange={(e) => updProfile(idx, { base_url: e.target.value })}
                    />
                  </div>

                  <div className="row">
                    <label>模型</label>
                    <input
                      className="input-text mono"
                      placeholder="deepseek-chat"
                      value={p.model}
                      onChange={(e) => updProfile(idx, { model: e.target.value })}
                    />
                  </div>

                  <div className="row">
                    <label>思考模式</label>
                    <select
                      className="input-text"
                      value={p.thinking || ""}
                      onChange={(e) => updProfile(idx, { thinking: e.target.value })}
                    >
                      <option value="">默认</option>
                      <option value="off">关闭</option>
                      <option value="low">低</option>
                      <option value="high">高</option>
                      <option value="max">最大</option>
                    </select>
                  </div>

                  <div className="row">
                    <label>API Key</label>
                    <input
                      className="input-text mono"
                      type="password"
                      autoComplete="off"
                      placeholder={p.has_key ? "留空不修改" : "sk-..."}
                      value={p.api_key}
                      onChange={(e) => updProfile(idx, { api_key: e.target.value })}
                    />
                  </div>

                  <div className="ops">
                    <button
                      type="button"
                      className="btn quiet"
                      disabled={testingId === p.id}
                      onClick={() => handleTest(p)}
                    >
                      {testingId === p.id ? "测试中…" : "测试连接"}
                    </button>
                    <button
                      type="button"
                      className="btn quiet"
                      onClick={() => delProfile(idx)}
                    >
                      删除
                    </button>
                  </div>
                </div>
              ))}

              <div>
                <button type="button" className="btn" onClick={addProfile}>
                  添加配置
                </button>
              </div>

              <div className="ai-prompt">
                <h4>提示词</h4>
                <textarea
                  placeholder={cfg.defaultPrompt || "默认提示词"}
                  value={cfg.prompt}
                  onChange={(e) => setCfg((c) => (c ? { ...c, prompt: e.target.value } : c))}
                />
                {cfg.prompt && (
                  <button
                    type="button"
                    className="btn quiet"
                    style={{ marginTop: 6 }}
                    onClick={() => setCfg((c) => (c ? { ...c, prompt: "" } : c))}
                  >
                    恢复默认
                  </button>
                )}
              </div>
            </div>

            <footer>
              <button type="button" className="btn" onClick={onClose}>
                取消
              </button>
              <button
                type="button"
                className="btn primary"
                disabled={saving}
                onClick={handleSave}
              >
                {saving ? "保存中…" : "保存"}
              </button>
            </footer>
          </>
        )}
      </aside>
    </>
  );
}

export interface SummaryViewProps {
  transport: DitingTransport;
  users: UserConfig[];
  initialUser: string | null;
  toast: (text: string, kind?: "info" | "error") => void;
}

export function SummaryView({ transport, users, initialUser, toast }: SummaryViewProps) {
  const [who, setWho] = useState<string>(() => initialUser || users[0]?.name || "");
  const [date, setDate] = useState<string>(() => todayStr());
  const [rec, setRec] = useState<SummaryRecord | null>(null);
  const [count, setCount] = useState<number | null>(null);
  const [doneSet, setDoneSet] = useState<Set<string>>(() => new Set());
  const [pending, setPending] = useState<Record<string, number>>({});
  const [nowTs, setNowTs] = useState<number>(() => Date.now());
  const [err, setErr] = useState("");
  const [aiDrawerOpen, setAiDrawerOpen] = useState(false);
  const [aiVersion, setAiVersion] = useState(0);

  const seqRef = useRef(0);
  const viewKey = `${who}|${date}`;
  const viewKeyRef = useRef(viewKey);
  viewKeyRef.current = viewKey;

  const busy = Boolean(pending[viewKey]);
  const elapsed = busy ? Math.max(0, Math.floor((nowTs - pending[viewKey]) / 1000)) : 0;
  const anyPending = Object.keys(pending).length > 0;
  const today = todayStr();

  useEffect(() => {
    if (!anyPending) return;
    setNowTs(Date.now());
    const id = setInterval(() => setNowTs(Date.now()), 1000);
    return () => clearInterval(id);
  }, [anyPending]);

  useEffect(() => {
    if (!who && users[0]) setWho(users[0].name);
  }, [who, users]);

  useEffect(() => {
    if (!who) return;
    const mySeq = ++seqRef.current;
    setRec(null);
    setCount(null);
    setErr("");
    transport
      .getAiSummary(who, date)
      .then((d) => {
        if (mySeq !== seqRef.current) return;
        setRec(d.summary ?? null);
        setCount(d.current_count);
        setDoneSet(new Set(d.done || []));
      })
      .catch((e) => {
        if (mySeq === seqRef.current) setErr((e as Error).message);
      });
  }, [transport, who, date, aiVersion]);

  const handleGenerate = async (force: boolean) => {
    if (!who || pending[viewKey]) return;
    const targetName = who;
    const targetDate = date;
    const targetKey = viewKey;
    setPending((p) => ({ ...p, [targetKey]: Date.now() }));
    setErr("");
    try {
      const resp = await transport.generateAiSummary(targetName, targetDate, force);
      if (viewKeyRef.current === targetKey) {
        seqRef.current += 1;
        setRec(resp.summary);
        setCount(resp.summary.item_count);
      }
      if (viewKeyRef.current.endsWith(`|${targetDate}`)) {
        setDoneSet((prev) => new Set([...prev, targetName]));
      }
      if (!resp.cached) {
        toast(viewKeyRef.current === targetKey ? "日报已生成" : `${targetName} 日报已生成`);
      }
    } catch (e) {
      const msg = (e as Error).message;
      if (viewKeyRef.current === targetKey) setErr(msg);
      else toast(`${targetName} 生成失败：${msg}`, "error");
    } finally {
      setPending((p) => {
        const next = { ...p };
        delete next[targetKey];
        return next;
      });
    }
  };

  const renderedBody = useMemo(() => (rec ? renderMarkdown(rec.text) : null), [rec]);
  const stale = Boolean(rec && count !== null && count > (rec.item_count || 0));

  return (
    <div className="subview-scroll">
      <div className="sum">
        <div className="sum-bar">
          <div className="who">
            {users.map((u) => {
              const isDone = doneSet.has(u.name);
              const style = u.color ? ({ "--uc": u.color } as React.CSSProperties) : undefined;
              return (
                <button
                  type="button"
                  key={`${u.source}:${u.uid}`}
                  className={`chip${who === u.name ? " on" : ""}${isDone ? " done" : ""}`}
                  style={style}
                  title={u.name}
                  onClick={() => setWho(u.name)}
                >
                  <i />
                  <span>{u.name}</span>
                  {isDone && Icons.check}
                </button>
              );
            })}
          </div>

          <span className="spacer" />

          <div className="date">
            <button
              type="button"
              className="btn quiet"
              title="前一天"
              onClick={() => setDate((d) => shiftDate(d, -1))}
            >
              {Icons.left}
            </button>
            <input
              type="date"
              value={date}
              max={today}
              onChange={(e) => {
                if (e.target.value) setDate(e.target.value);
              }}
            />
            <button
              type="button"
              className="btn quiet"
              title="后一天"
              disabled={date >= today}
              onClick={() => setDate((d) => shiftDate(d, 1))}
            >
              {Icons.right}
            </button>
          </div>

          <button
            type="button"
            className="btn primary"
            disabled={busy || !who || count === 0}
            onClick={() => handleGenerate(Boolean(rec))}
          >
            {Icons.spark}
            <span className="lbl">
              {busy ? `生成中 ${fmtElapsed(elapsed)}` : rec ? "重新生成" : "生成日报"}
            </span>
          </button>

          <button
            type="button"
            className="btn quiet"
            title="AI 设置"
            onClick={() => setAiDrawerOpen(true)}
          >
            {Icons.gear}
          </button>
        </div>

        <div className="sum-meta">
          <span>
            有效动态 <b>{count === null ? "…" : count}</b> 条
          </span>
          {rec && (
            <>
              <span>
                生成于 <b>{rec.created_at}</b>
              </span>
              <span>
                模型 <b>{rec.model || "—"}</b>
              </span>
              <span>
                基于 <b>{rec.item_count}</b> 条
              </span>
            </>
          )}
          {stale && rec && count !== null && (
            <span className="warn">新增 {count - rec.item_count} 条动态</span>
          )}
        </div>

        {busy && (
          <div className="sum-wait">
            <i />
            <span>生成中 {fmtElapsed(elapsed)}</span>
          </div>
        )}
        {!busy && err && <div className="sum-err">{err}</div>}
        {!busy && !err && rec && <div className="sum-body">{renderedBody}</div>}
        {!busy && !err && !rec && count !== null && (
          <p className="empty">{count === 0 ? "当天无动态" : "未生成日报"}</p>
        )}
        {!users.length && <p className="empty">暂无用户</p>}
      </div>

      {aiDrawerOpen && (
        <AiDrawer
          transport={transport}
          onClose={() => setAiDrawerOpen(false)}
          onSaved={() => setAiVersion((v) => v + 1)}
          toast={toast}
        />
      )}
    </div>
  );
}
