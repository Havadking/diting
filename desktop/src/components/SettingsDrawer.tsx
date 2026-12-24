// 设置抽屉：用户管理（股吧/同花顺探测添加、改色/分组/关注等级/专属音/静音/隐藏/TTS/查追加/删除）、分组管理、轮询与代理参数、桌面原生设置

import React, { useEffect, useState } from "react";
import type { DitingTransport } from "../api/transport";
import { PALETTE, PRIORITY_LABELS } from "../store/feedStore";
import { UI_ZOOM_MAX, UI_ZOOM_MIN, UI_ZOOM_PRESETS, UI_ZOOM_STEP } from "../store/prefs";
import type {
  AppConfig,
  AppInfoResp,
  DesktopSettings,
  GroupConfig,
  ManageConfigResp,
  TtsProvider,
  TtsVoiceOption,
  UserConfig,
  UserSource,
  WatchPriority,
} from "../types/domain";
import { playSound, SOUNDS } from "../utils/sound";
import { Icons } from "./Icons";

type TabId = "users" | "groups" | "engine" | "desktop";

const PRESET_DOUBAO_VOICES: TtsVoiceOption[] = [
  { id: "multi_female_tuanzi_v3_uranus_bigtts", label: "团子" },
  { id: "multi_female_xiaohe_taiwan_v3_uranus_bigtts", label: "小何（台湾）" },
  { id: "multi_male_taocheng_v3_uranus_bigtts", label: "陶成" },
  { id: "zh_female_cancan_mars_bigtts", label: "灿灿" },
];

interface PendingUser {
  uid: string;
  source: UserSource;
  name: string;
  color: string | null;
  group: string | null;
  mute: boolean;
  hidden: boolean;
  sound: string | null;
  tts: boolean;
  tts_voice: string | null;
  check_appends: boolean | null;
  priority: WatchPriority;
}

export interface SettingsDrawerProps {
  transport: DitingTransport;
  users: UserConfig[];
  groups: GroupConfig[];
  config: AppConfig;
  desktop: DesktopSettings;
  uiZoom: number;
  onChangeUiZoom: (pct: number) => void;
  onClose: () => void;
  onConfigSaved: (resp: ManageConfigResp) => void;
  onDesktopUpdated: (next: DesktopSettings) => void;
  toast: (text: string, kind?: "info" | "error") => void;
}

function userKey(source: UserSource, uid: string): string {
  return `${source}:${uid}`;
}

function toPendingUsers(users: UserConfig[]): Record<string, PendingUser> {
  const out: Record<string, PendingUser> = {};
  for (const u of users) {
    out[userKey(u.source, u.uid)] = {
      uid: String(u.uid),
      source: u.source,
      name: u.name,
      color: u.own_color ?? null,
      group: u.group ?? null,
      mute: Boolean(u.mute),
      hidden: Boolean(u.hidden),
      sound: u.sound ?? null,
      tts: Boolean(u.tts),
      tts_voice: u.tts_voice ?? null,
      check_appends: u.check_appends,
      priority: u.priority || "normal",
    };
  }
  return out;
}

export function SettingsDrawer({
  transport,
  users,
  groups,
  config,
  desktop,
  uiZoom,
  onChangeUiZoom,
  onClose,
  onConfigSaved,
  onDesktopUpdated,
  toast,
}: SettingsDrawerProps) {
  const [tab, setTab] = useState<TabId>("users");

  // 待保存的用户、分组与轮询参数
  const [pendUsers, setPendUsers] = useState<Record<string, PendingUser>>(() =>
    toPendingUsers(users),
  );
  const [pendGroups, setPendGroups] = useState<GroupConfig[]>(() =>
    groups.map((g) => ({ ...g })),
  );
  const [pollSec, setPollSec] = useState(config.poll_interval_seconds || 60);
  const [appendSec, setAppendSec] = useState(config.append_check_interval_seconds || 300);
  const [thsSec, setThsSec] = useState(config.ths_poll_interval_seconds || 180);
  const [appendWindowHours, setAppendWindowHours] = useState(config.append_window_hours || 24);
  const [monitorPosts, setMonitorPosts] = useState(config.monitor_posts ?? true);
  const [monitorReplies, setMonitorReplies] = useState(config.monitor_replies ?? true);
  const [proxy, setProxy] = useState(config.proxy || "");
  const [ttsRate, setTtsRate] = useState(config.tts_rate || 1.0);
  const [ttsVolume, setTtsVolume] = useState(config.tts_volume ?? 80);

  // 桌面原生设置草稿
  const [pendDesktop, setPendDesktop] = useState<DesktopSettings>(() => ({
    ...desktop,
    priority_sounds: { ...desktop.priority_sounds },
    doubao_custom_voices: [...(desktop.doubao_custom_voices || [])],
  }));
  const [showDoubaoKey, setShowDoubaoKey] = useState(false);
  const [newVoiceId, setNewVoiceId] = useState("");
  const [newVoiceLabel, setNewVoiceLabel] = useState("");
  const [testingTts, setTestingTts] = useState(false);

  // 添加用户表单
  const [addSrc, setAddSrc] = useState<UserSource>("guba");
  const [uidInput, setUidInput] = useState("");
  const [nameInput, setNameInput] = useState("");
  const [probing, setProbing] = useState(false);
  const [adding, setAdding] = useState(false);

  // 新建分组表单
  const [newGroup, setNewGroup] = useState("");

  // 保存与应用信息
  const [saving, setSaving] = useState(false);
  const [appInfo, setAppInfo] = useState<AppInfoResp | null>(null);
  const [lanBusy, setLanBusy] = useState(false);
  const [lanUrls, setLanUrls] = useState<string[]>([]);
  const [lanRunning, setLanRunning] = useState<boolean>(Boolean(desktop.lan_enabled));
  const [lanPort, setLanPort] = useState<number>(desktop.lan_port || 17777);

  useEffect(() => {
    setPendUsers(toPendingUsers(users));
  }, [users]);

  useEffect(() => {
    setPendGroups(groups.map((g) => ({ ...g })));
  }, [groups]);

  useEffect(() => {
    setPendDesktop({
      ...desktop,
      priority_sounds: { ...desktop.priority_sounds },
      doubao_custom_voices: [...(desktop.doubao_custom_voices || [])],
    });
    setLanRunning(Boolean(desktop.lan_enabled));
    setLanPort(desktop.lan_port || 17777);
  }, [desktop]);

  useEffect(() => {
    transport
      .getAppInfo()
      .then((info) => {
        setAppInfo(info);
        if (info.lan_urls && info.lan_urls.length > 0) {
          setLanUrls(info.lan_urls);
        }
      })
      .catch(() => {});
  }, [transport]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

  const groupColorOf = (gName: string | null): string | null => {
    if (!gName) return null;
    return pendGroups.find((g) => g.name === gName)?.color ?? null;
  };

  const updUser = (key: string, patch: Partial<PendingUser>) => {
    setPendUsers((prev) => ({
      ...prev,
      [key]: { ...prev[key], ...patch },
    }));
  };

  const updGroup = (index: number, patch: Partial<GroupConfig>) => {
    setPendGroups((prev) => prev.map((g, i) => (i === index ? { ...g, ...patch } : g)));
  };

  const renameGroup = (index: number, nextName: string) => {
    const oldName = pendGroups[index]?.name;
    updGroup(index, { name: nextName });
    if (!oldName) return;
    setPendUsers((prev) => {
      const next: Record<string, PendingUser> = {};
      for (const [k, u] of Object.entries(prev)) {
        next[k] = u.group === oldName ? { ...u, group: nextName } : u;
      }
      return next;
    });
  };

  const moveGroup = (index: number, delta: number) => {
    setPendGroups((prev) => {
      const target = index + delta;
      if (target < 0 || target >= prev.length) return prev;
      const copy = prev.slice();
      [copy[index], copy[target]] = [copy[target], copy[index]];
      return copy;
    });
  };

  const delGroup = (index: number) => {
    const g = pendGroups[index];
    if (!g) return;
    const members = Object.values(pendUsers).filter((u) => u.group === g.name).length;
    if (members > 0 && !window.confirm(`删除分组「${g.name}」？（${members} 位用户将变为未分组）`)) {
      return;
    }
    setPendGroups((prev) => prev.filter((_, i) => i !== index));
    setPendUsers((prev) => {
      const next: Record<string, PendingUser> = {};
      for (const [k, u] of Object.entries(prev)) {
        next[k] = u.group === g.name ? { ...u, group: null } : u;
      }
      return next;
    });
  };

  const addGroup = () => {
    const name = newGroup.trim();
    if (!name) return;
    if (name.length > 20) {
      toast("分组名最多 20 字", "error");
      return;
    }
    if (pendGroups.some((g) => g.name === name)) {
      toast("分组名已存在", "error");
      return;
    }
    setPendGroups((prev) => [...prev, { name, color: null }]);
    setNewGroup("");
  };

  const handleProbe = async () => {
    const raw = uidInput.trim();
    if (!raw || (addSrc === "guba" && !/^\d+$/.test(raw))) {
      toast("请输入有效数字 UID", "error");
      return;
    }
    setProbing(true);
    try {
      const info = await transport.probeUser({ uid: raw, source: addSrc });
      setUidInput(info.uid);
      setNameInput(info.name || "");
      toast(`已识别：${info.name || info.uid}`);
    } catch (e) {
      toast(`探测失败：${(e as Error).message}`, "error");
    } finally {
      setProbing(false);
    }
  };

  const handleAddUser = async () => {
    let uid = uidInput.trim();
    if (!uid || (addSrc === "guba" && !/^\d+$/.test(uid))) {
      toast("请输入有效数字 UID", "error");
      return;
    }
    setAdding(true);
    try {
      let name = nameInput.trim();
      if (!/^\d+$/.test(uid)) {
        const info = await transport.probeUser({ uid, source: addSrc });
        uid = info.uid;
        if (!name) name = info.name || "";
      }
      if (users.some((u) => String(u.uid) === uid && u.source === addSrc)) {
        toast("该用户已在列表中", "error");
        return;
      }
      const resp = await transport.manageConfig({
        action: "add",
        user: { uid, name: name || undefined, source: addSrc },
      });
      onConfigSaved(resp);
      setUidInput("");
      setNameInput("");
      toast("已添加用户");
    } catch (e) {
      toast(`添加失败：${(e as Error).message}`, "error");
    } finally {
      setAdding(false);
    }
  };

  const handleDelUser = async (u: UserConfig) => {
    if (!window.confirm(`删除 ${u.name} (${u.uid})？`)) return;
    try {
      const resp = await transport.manageConfig({
        action: "delete",
        uid: String(u.uid),
        source: u.source,
      });
      onConfigSaved(resp);
      toast(`已删除 ${u.name}`);
    } catch (e) {
      toast(`删除失败：${(e as Error).message}`, "error");
    }
  };

  const handleTestToast = async () => {
    try {
      await transport.controlMonitor({ action: "test_toast" });
      toast("已发送测试通知");
    } catch (e) {
      toast(`测试通知失败：${(e as Error).message}`, "error");
    }
  };

  const allVoices: TtsVoiceOption[] = (() => {
    const seen = new Set<string>();
    const list: TtsVoiceOption[] = [];
    for (const v of [...PRESET_DOUBAO_VOICES, ...(pendDesktop.doubao_custom_voices || [])]) {
      const id = v.id.trim();
      if (!id || seen.has(id)) continue;
      seen.add(id);
      list.push({ id, label: v.label.trim() || id });
    }
    return list;
  })();

  const handleAddCustomVoice = () => {
    const id = newVoiceId.trim();
    if (!id) return;
    if (!/^[A-Za-z0-9_.-]{1,120}$/.test(id)) {
      toast("音色 ID 仅支持字母、数字、下划线和连字符", "error");
      return;
    }
    if (allVoices.some((v) => v.id === id)) {
      toast("该音色已存在", "error");
      return;
    }
    const label = newVoiceLabel.trim() || id;
    setPendDesktop((d) => ({
      ...d,
      doubao_custom_voices: [...(d.doubao_custom_voices || []), { id, label }],
    }));
    setNewVoiceId("");
    setNewVoiceLabel("");
  };

  const handleRemoveCustomVoice = (id: string) => {
    setPendDesktop((d) => ({
      ...d,
      doubao_custom_voices: (d.doubao_custom_voices || []).filter((v) => v.id !== id),
      doubao_default_voice:
        d.doubao_default_voice === id ? PRESET_DOUBAO_VOICES[0].id : d.doubao_default_voice,
    }));
    setPendUsers((prev) => {
      const next = { ...prev };
      for (const k of Object.keys(next)) {
        if (next[k].tts_voice === id) {
          next[k] = { ...next[k], tts_voice: null };
        }
      }
      return next;
    });
  };

  const handleTestTts = async (text = "谛听语音播报测试", voiceOverride?: string) => {
    setTestingTts(true);
    try {
      const isDoubao = pendDesktop.tts_provider === "doubao";
      const resp = await transport.controlMonitor({
        action: "test_tts",
        text,
        rate: Number(ttsRate) || 1.0,
        volume: Math.round(Number(ttsVolume) || 80),
        voice: isDoubao ? voiceOverride || pendDesktop.doubao_default_voice : undefined,
        provider: pendDesktop.tts_provider,
        api_key: isDoubao ? pendDesktop.doubao_api_key : undefined,
      });
      if (resp && resp.ok === false) {
        toast(resp.error || "语音测试失败", "error");
      }
    } catch (e) {
      toast(`语音测试失败：${(e as Error).message}`, "error");
    } finally {
      setTestingTts(false);
    }
  };

  const handleToggleLan = async (nextEnabled: boolean, targetPort = lanPort) => {
    const validPort = Math.max(1024, Math.min(65535, Math.round(Number(targetPort) || 17777)));
    setLanPort(validPort);
    setLanBusy(true);
    try {
      const status = await transport.toggleLanServer(nextEnabled, validPort);
      setLanRunning(status.running);
      setLanPort(status.port);
      setLanUrls(status.urls || []);
      setPendDesktop((d) => ({ ...d, lan_enabled: status.running, lan_port: status.port }));
      onDesktopUpdated({
        ...desktop,
        lan_enabled: status.running,
        lan_port: status.port,
      });
      toast(status.running ? `局域网服务已启动 (${status.port})` : "局域网服务已停止");
    } catch (e) {
      toast(`局域网服务操作失败：${(e as Error).message}`, "error");
    } finally {
      setLanBusy(false);
    }
  };

  const handleCopyUrl = async (url: string) => {
    try {
      await navigator.clipboard.writeText(url);
      toast("已复制地址");
    } catch {
      toast(url);
    }
  };

  const handleSaveAll = async () => {
    setSaving(true);
    try {
      const cleanedGroups = pendGroups
        .map((g) => ({ name: g.name.trim(), color: g.color || null }))
        .filter((g) => g.name.length > 0);

      const cleanedUsers = users.map((orig) => {
        const k = userKey(orig.source, orig.uid);
        const p = pendUsers[k];
        return {
          uid: String(orig.uid),
          source: orig.source,
          name: (p?.name ?? orig.name).trim() || orig.name,
          color: p?.color || null,
          group: p?.group || null,
          mute: Boolean(p?.mute),
          hidden: Boolean(p?.hidden),
          sound: p?.sound || null,
          tts: Boolean(p?.tts),
          tts_voice: p?.tts_voice || null,
          check_appends: orig.source === "guba" ? Boolean(p?.check_appends) : null,
          priority: p?.priority || "normal",
        };
      });

      const cfgResp = await transport.manageConfig({
        action: "update_all",
        users: cleanedUsers,
        groups: cleanedGroups,
        config: {
          poll_interval_seconds: Math.max(10, Number(pollSec) || 60),
          append_check_interval_seconds: Math.max(30, Number(appendSec) || 300),
          ths_poll_interval_seconds: Math.max(30, Number(thsSec) || 180),
          append_window_hours: Math.max(1, Number(appendWindowHours) || 24),
          monitor_posts: monitorPosts,
          monitor_replies: monitorReplies,
          proxy: proxy.trim() ? proxy.trim() : null,
          tts_rate: Number(ttsRate) || 1.0,
          tts_volume: Math.max(0, Math.min(100, Math.round(Number(ttsVolume) || 80))),
        },
      });
      onConfigSaved(cfgResp);

      const deskResp = await transport.updateDesktopSettings({
        always_on_top: pendDesktop.always_on_top,
        close_to_tray: pendDesktop.close_to_tray,
        start_minimized: pendDesktop.start_minimized,
        autostart: pendDesktop.autostart,
        notify_enabled: pendDesktop.notify_enabled,
        sound_enabled: pendDesktop.sound_enabled,
        default_sound: pendDesktop.default_sound,
        sound_volume: pendDesktop.sound_volume,
        priority_sounds: pendDesktop.priority_sounds,
        ui_zoom: uiZoom,
        tts_provider: pendDesktop.tts_provider,
        doubao_api_key: pendDesktop.doubao_api_key.trim(),
        doubao_default_voice: pendDesktop.doubao_default_voice,
        doubao_custom_voices: pendDesktop.doubao_custom_voices,
      });
      onDesktopUpdated(deskResp);

      toast("设置已保存");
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
      <aside className="drawer" role="dialog" aria-modal="true" aria-label="设置">
        <header>
          <h3>设置</h3>
          <span className="spacer" />
          <button type="button" className="btn quiet" onClick={onClose}>
            关闭
          </button>
        </header>

        <div className="drawer-tabs" role="tablist">
          <button
            type="button"
            role="tab"
            aria-selected={tab === "users"}
            className={`drawer-tab${tab === "users" ? " on" : ""}`}
            onClick={() => setTab("users")}
          >
            监控用户 ({users.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "groups"}
            className={`drawer-tab${tab === "groups" ? " on" : ""}`}
            onClick={() => setTab("groups")}
          >
            分组 ({pendGroups.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "engine"}
            className={`drawer-tab${tab === "engine" ? " on" : ""}`}
            onClick={() => setTab("engine")}
          >
            轮询与代理
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "desktop"}
            className={`drawer-tab${tab === "desktop" ? " on" : ""}`}
            onClick={() => setTab("desktop")}
          >
            {transport.isDesktop ? "桌面与提醒" : "提醒与语音"}
          </button>
        </div>

        <div className="drawer-body">
          {tab === "users" && (
            <>
              <div className="section-box">
                <h4>添加用户</h4>
                <div className="add-form">
                  <select
                    className="grp-sel"
                    value={addSrc}
                    onChange={(e) => setAddSrc(e.target.value as UserSource)}
                  >
                    <option value="guba">股吧</option>
                    <option value="ths">同花顺</option>
                  </select>
                  <input
                    className="input-text uid-input"
                    placeholder={addSrc === "ths" ? "UID 或链接" : "数字 UID"}
                    value={uidInput}
                    onChange={(e) => setUidInput(e.target.value)}
                    onKeyDown={(e) => e.key === "Enter" && handleProbe()}
                  />
                  <button
                    type="button"
                    className="btn quiet"
                    disabled={probing}
                    onClick={handleProbe}
                  >
                    {probing ? "探测中…" : "探测昵称"}
                  </button>
                  <input
                    className="input-text name-input"
                    placeholder="备注名"
                    value={nameInput}
                    onChange={(e) => setNameInput(e.target.value)}
                    onKeyDown={(e) => e.key === "Enter" && handleAddUser()}
                  />
                  <button
                    type="button"
                    className="btn primary"
                    disabled={adding}
                    onClick={handleAddUser}
                  >
                    {adding ? "添加中…" : "添加"}
                  </button>
                </div>
              </div>

              <div className="user-list">
                {users.map((u) => {
                  const k = userKey(u.source, u.uid);
                  const p = pendUsers[k];
                  if (!p) return null;
                  const gc = groupColorOf(p.group);
                  const eff = p.color || gc;
                  const rowStyle = eff ? ({ "--uc": eff } as React.CSSProperties) : undefined;

                  return (
                    <div className="srow" key={k} style={rowStyle}>
                      <div className="who">
                        <div className="who-top">
                          <input
                            className="uname-edit"
                            value={p.name}
                            placeholder="备注名"
                            onChange={(e) => updUser(k, { name: e.target.value })}
                          />
                          <span className="uid-meta">
                            {u.source === "ths" && <em className="src-tag">同花顺</em>}
                            {u.uid}
                          </span>
                        </div>
                        <div className="who-sels">
                          {pendGroups.length > 0 && (
                            <select
                              className="grp-sel"
                              value={p.group || ""}
                              title="所属分组"
                              onChange={(e) => updUser(k, { group: e.target.value || null })}
                            >
                              <option value="">未分组</option>
                              {pendGroups.map((g) => (
                                <option key={g.name} value={g.name}>
                                  {g.name}
                                </option>
                              ))}
                            </select>
                          )}

                          <select
                            className="grp-sel"
                            value={p.priority}
                            title="关注等级"
                            onChange={(e) =>
                              updUser(k, { priority: e.target.value as WatchPriority })
                            }
                          >
                            {(["high", "normal", "low"] as WatchPriority[]).map((lv) => (
                              <option key={lv} value={lv}>
                                {PRIORITY_LABELS[lv]}
                              </option>
                            ))}
                          </select>

                          <select
                            className="grp-sel snd-sel"
                            value={p.sound || ""}
                            disabled={p.mute || p.hidden}
                            title="专属提示音"
                            onChange={(e) => {
                              const v = e.target.value || null;
                              updUser(k, { sound: v });
                              const previewId =
                                v ||
                                pendDesktop.priority_sounds[p.priority] ||
                                pendDesktop.default_sound;
                              playSound(previewId, pendDesktop.sound_volume);
                            }}
                          >
                            <option value="">跟随等级</option>
                            {SOUNDS.map((s) => (
                              <option key={s.id} value={s.id}>
                                {s.label}
                              </option>
                            ))}
                          </select>
                          {pendDesktop.tts_provider === "doubao" && (
                            <select
                              className="grp-sel snd-sel"
                              value={p.tts_voice || ""}
                              disabled={!p.tts || p.mute || p.hidden}
                              title="播报音色"
                              onChange={(e) => {
                                const v = e.target.value || null;
                                updUser(k, { tts_voice: v });
                                if (
                                  p.tts &&
                                  !p.mute &&
                                  !p.hidden &&
                                  pendDesktop.doubao_api_key.trim()
                                ) {
                                  const label =
                                    allVoices.find((item) => item.id === v)?.label || "默认";
                                  void handleTestTts(
                                    `${p.name || u.name}，当前音色${label}`,
                                    v || pendDesktop.doubao_default_voice,
                                  );
                                }
                              }}
                            >
                              <option value="">跟随默认</option>
                              {allVoices.map((v) => (
                                <option key={v.id} value={v.id}>
                                  {v.label}
                                </option>
                              ))}
                            </select>
                          )}
                        </div>
                      </div>

                      <div className="toggles">
                        <label
                          className={`tg${p.mute ? " on" : ""}`}
                          onClick={() => updUser(k, { mute: !p.mute })}
                        >
                          <i />
                          静音
                        </label>
                        <label
                          className={`tg${p.hidden ? " on" : ""}`}
                          onClick={() => updUser(k, { hidden: !p.hidden })}
                        >
                          <i />
                          隐藏
                        </label>
                        <label
                          className={`tg${p.tts ? " on" : ""}${p.mute || p.hidden ? " dim" : ""}`}
                          onClick={() => {
                            const next = !p.tts;
                            updUser(k, { tts: next });
                            if (next && !p.mute && !p.hidden) {
                              void handleTestTts(
                                `已开启 ${p.name || u.name} 语音播报`,
                                p.tts_voice || pendDesktop.doubao_default_voice,
                              );
                            }
                          }}
                        >
                          <i />
                          语音
                        </label>
                        {u.source === "guba" && (
                          <label
                            className={`tg${p.check_appends ? " on" : ""}`}
                            onClick={() => updUser(k, { check_appends: !p.check_appends })}
                          >
                            <i />
                            查追加
                          </label>
                        )}
                        <button
                          type="button"
                          className="btn-del"
                          title="删除"
                          onClick={() => handleDelUser(u)}
                        >
                          {Icons.trash}
                        </button>
                      </div>

                      <div className="swatches">
                        <button
                          type="button"
                          className={`swatch none${!p.color ? " on" : ""}`}
                          style={
                            gc
                              ? ({ "--c": gc, borderColor: gc, color: gc } as React.CSSProperties)
                              : undefined
                          }
                          onClick={() => updUser(k, { color: null })}
                        >
                          {gc ? "组色" : "默认"}
                        </button>
                        {PALETTE.map(([nm, hx]) => (
                          <button
                            type="button"
                            key={hx}
                            className={`swatch${
                              (p.color || "").toLowerCase() === hx.toLowerCase() ? " on" : ""
                            }`}
                            title={nm}
                            style={{ "--c": hx } as React.CSSProperties}
                            onClick={() => updUser(k, { color: hx })}
                          />
                        ))}
                      </div>
                    </div>
                  );
                })}
                {!users.length && <p className="empty">暂无用户</p>}
              </div>
            </>
          )}

          {tab === "groups" && (
            <div className="section-box">
              <h4>分组列表</h4>
              {pendGroups.map((g, idx) => (
                <div className="grp-row" key={idx}>
                  <div className="grp-ord">
                    <button
                      type="button"
                      className="btn-mini"
                      disabled={idx === 0}
                      onClick={() => moveGroup(idx, -1)}
                    >
                      ▲
                    </button>
                    <button
                      type="button"
                      className="btn-mini"
                      disabled={idx === pendGroups.length - 1}
                      onClick={() => moveGroup(idx, 1)}
                    >
                      ▼
                    </button>
                  </div>
                  <input
                    className="uname-edit grp-name"
                    value={g.name}
                    maxLength={20}
                    style={g.color ? ({ "--uc": g.color } as React.CSSProperties) : undefined}
                    onChange={(e) => renameGroup(idx, e.target.value)}
                  />
                  <span className="grp-n">
                    {Object.values(pendUsers).filter((u) => u.group === g.name).length} 人
                  </span>
                  <div className="swatches">
                    <button
                      type="button"
                      className={`swatch none${!g.color ? " on" : ""}`}
                      onClick={() => updGroup(idx, { color: null })}
                    >
                      无
                    </button>
                    {PALETTE.map(([nm, hx]) => (
                      <button
                        type="button"
                        key={hx}
                        className={`swatch${
                          (g.color || "").toLowerCase() === hx.toLowerCase() ? " on" : ""
                        }`}
                        title={nm}
                        style={{ "--c": hx } as React.CSSProperties}
                        onClick={() => updGroup(idx, { color: hx })}
                      />
                    ))}
                  </div>
                  <button
                    type="button"
                    className="btn-del"
                    title="删除分组"
                    onClick={() => delGroup(idx)}
                  >
                    {Icons.trash}
                  </button>
                </div>
              ))}
              {!pendGroups.length && <p className="empty">暂无分组</p>}
              <div className="add-form" style={{ marginTop: 10 }}>
                <input
                  className="input-text name-input"
                  placeholder="分组名"
                  value={newGroup}
                  maxLength={20}
                  onChange={(e) => setNewGroup(e.target.value)}
                  onKeyDown={(e) => e.key === "Enter" && addGroup()}
                />
                <button type="button" className="btn" onClick={addGroup}>
                  新建分组
                </button>
              </div>
            </div>
          )}

          {tab === "engine" && (
            <>
              <div className="section-box">
                <h4>轮询参数</h4>
                <div className="cfg-row">
                  <label>
                    股吧间隔
                    <input
                      type="number"
                      className="input-text"
                      min={10}
                      max={3600}
                      value={pollSec}
                      onChange={(e) => setPollSec(Number(e.target.value))}
                    />
                    秒
                  </label>
                  <label>
                    同花顺间隔
                    <input
                      type="number"
                      className="input-text"
                      min={30}
                      max={3600}
                      value={thsSec}
                      onChange={(e) => setThsSec(Number(e.target.value))}
                    />
                    秒
                  </label>
                </div>
                <div className="cfg-row">
                  <label>
                    查追加间隔
                    <input
                      type="number"
                      className="input-text"
                      min={30}
                      max={7200}
                      value={appendSec}
                      onChange={(e) => setAppendSec(Number(e.target.value))}
                    />
                    秒
                  </label>
                  <label>
                    追加窗口
                    <input
                      type="number"
                      className="input-text"
                      min={1}
                      max={168}
                      value={appendWindowHours}
                      onChange={(e) => setAppendWindowHours(Number(e.target.value))}
                    />
                    小时
                  </label>
                </div>
                <div className="cfg-row">
                  <label
                    className={`tg${monitorPosts ? " on" : ""}`}
                    onClick={() => setMonitorPosts((v) => !v)}
                  >
                    <i />
                    监控发帖
                  </label>
                  <label
                    className={`tg${monitorReplies ? " on" : ""}`}
                    onClick={() => setMonitorReplies((v) => !v)}
                  >
                    <i />
                    监控评论
                  </label>
                </div>
              </div>

              <div className="section-box">
                <h4>网络代理</h4>
                <div className="cfg-row">
                  <label>
                    代理地址
                    <input
                      className="input-text proxy-input"
                      placeholder="http://127.0.0.1:7890"
                      value={proxy}
                      onChange={(e) => setProxy(e.target.value)}
                    />
                  </label>
                </div>
              </div>
            </>
          )}

          {tab === "desktop" && (
            <>
              <div className="section-box">
                <h4>界面缩放</h4>
                <div className="zoom-presets">
                  {UI_ZOOM_PRESETS.map((pct) => (
                    <button
                      type="button"
                      key={pct}
                      className={`zoom-chip${uiZoom === pct ? " on" : ""}`}
                      onClick={() => onChangeUiZoom(pct)}
                    >
                      {pct}%
                    </button>
                  ))}
                </div>
                <div className="zoom-slider-row">
                  <input
                    type="range"
                    aria-label="界面缩放比例"
                    min={UI_ZOOM_MIN}
                    max={UI_ZOOM_MAX}
                    step={UI_ZOOM_STEP}
                    value={uiZoom}
                    onChange={(e) => onChangeUiZoom(Number(e.target.value))}
                  />
                  <b className="val-mono">{uiZoom}%</b>
                  <button
                    type="button"
                    className="btn quiet"
                    disabled={uiZoom === 100}
                    onClick={() => onChangeUiZoom(100)}
                  >
                    重置
                  </button>
                </div>
              </div>

              {transport.isDesktop && (
                <div className="section-box">
                  <h4>窗口与托盘</h4>
                  <div className="desk-toggles">
                    <label
                      className={`tg${pendDesktop.close_to_tray ? " on" : ""}`}
                      onClick={() =>
                        setPendDesktop((d) => ({ ...d, close_to_tray: !d.close_to_tray }))
                      }
                    >
                      <i />
                      关闭窗口最小化到托盘
                    </label>
                    <label
                      className={`tg${pendDesktop.start_minimized ? " on" : ""}`}
                      onClick={() =>
                        setPendDesktop((d) => ({ ...d, start_minimized: !d.start_minimized }))
                      }
                    >
                      <i />
                      启动时最小化到托盘
                    </label>
                    <label
                      className={`tg${pendDesktop.autostart ? " on" : ""}`}
                      onClick={() => setPendDesktop((d) => ({ ...d, autostart: !d.autostart }))}
                    >
                      <i />
                      开机自启
                    </label>
                    <label
                      className={`tg${pendDesktop.always_on_top ? " on" : ""}`}
                      onClick={() =>
                        setPendDesktop((d) => ({ ...d, always_on_top: !d.always_on_top }))
                      }
                    >
                      <i />
                      窗口置顶
                    </label>
                  </div>
                </div>
              )}

              {transport.isDesktop && (
                <div className="section-box">
                  <h4>局域网访问</h4>
                  <div className="cfg-row">
                    <label
                      className={`tg${lanRunning ? " on" : ""}${lanBusy ? " dim" : ""}`}
                      onClick={() => {
                        if (!lanBusy) void handleToggleLan(!lanRunning, lanPort);
                      }}
                    >
                      <i />
                      局域网服务
                    </label>
                    <label>
                      端口
                      <input
                        type="number"
                        className="input-text"
                        min={1024}
                        max={65535}
                        disabled={lanBusy}
                        value={lanPort}
                        onChange={(e) => setLanPort(Number(e.target.value))}
                      />
                    </label>
                    {lanRunning && (
                      <button
                        type="button"
                        className="btn quiet"
                        disabled={lanBusy}
                        onClick={() => void handleToggleLan(true, lanPort)}
                      >
                        应用端口
                      </button>
                    )}
                  </div>
                  {lanRunning && lanUrls.length > 0 && (
                    <div className="lan-urls">
                      {lanUrls.map((u) => (
                        <button
                          type="button"
                          key={u}
                          className="lan-url-btn"
                          title="点击复制"
                          onClick={() => void handleCopyUrl(u)}
                        >
                          {Icons.copy}
                          <span>{u}</span>
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              )}

              <div className="section-box">
                <h4>通知与分级提示音</h4>
                <div className="cfg-row">
                  <label
                    className={`tg${pendDesktop.notify_enabled ? " on" : ""}`}
                    onClick={() =>
                      setPendDesktop((d) => ({ ...d, notify_enabled: !d.notify_enabled }))
                    }
                  >
                    <i />
                    系统通知
                  </label>
                  <label
                    className={`tg${pendDesktop.sound_enabled ? " on" : ""}`}
                    onClick={() =>
                      setPendDesktop((d) => ({ ...d, sound_enabled: !d.sound_enabled }))
                    }
                  >
                    <i />
                    提示音
                  </label>
                  <span className="spacer" />
                  <button type="button" className="btn" onClick={handleTestToast}>
                    {Icons.bell}
                    测试通知
                  </button>
                </div>

                <div className="cfg-row">
                  <label>
                    音量
                    <input
                      type="range"
                      min={0}
                      max={100}
                      step={5}
                      value={pendDesktop.sound_volume}
                      onChange={(e) => {
                        const v = Number(e.target.value);
                        setPendDesktop((d) => ({ ...d, sound_volume: v }));
                      }}
                      onMouseUp={() =>
                        playSound(pendDesktop.default_sound, pendDesktop.sound_volume)
                      }
                    />
                    <b className="val-mono">{pendDesktop.sound_volume}%</b>
                  </label>
                  <label>
                    兜底音色
                    <select
                      className="grp-sel"
                      value={pendDesktop.default_sound}
                      onChange={(e) => {
                        const v = e.target.value;
                        setPendDesktop((d) => ({ ...d, default_sound: v }));
                        playSound(v, pendDesktop.sound_volume);
                      }}
                    >
                      {SOUNDS.map((s) => (
                        <option key={s.id} value={s.id}>
                          {s.label}
                        </option>
                      ))}
                    </select>
                  </label>
                </div>

                <div className="prio-sound-grid">
                  {(["high", "normal", "low"] as WatchPriority[]).map((lv) => {
                    const currentSound = pendDesktop.priority_sounds[lv];
                    return (
                      <div className="prio-sound-item" key={lv}>
                        <span className="plbl">{PRIORITY_LABELS[lv]}</span>
                        <div className="pctrl">
                          <select
                            className="grp-sel"
                            value={currentSound}
                            onChange={(e) => {
                              const v = e.target.value;
                              setPendDesktop((d) => ({
                                ...d,
                                priority_sounds: { ...d.priority_sounds, [lv]: v },
                              }));
                              playSound(v, pendDesktop.sound_volume);
                            }}
                          >
                            {SOUNDS.map((s) => (
                              <option key={s.id} value={s.id}>
                                {s.label}
                              </option>
                            ))}
                          </select>
                          <button
                            type="button"
                            className="iconbtn"
                            title="试听"
                            onClick={() => playSound(currentSound, pendDesktop.sound_volume)}
                          >
                            {Icons.volume}
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>

              <div className="section-box">
                <h4>语音播报</h4>
                <div className="cfg-row">
                  <label>
                    引擎
                    <select
                      className="grp-sel"
                      value={pendDesktop.tts_provider}
                      onChange={(e) =>
                        setPendDesktop((d) => ({
                          ...d,
                          tts_provider: e.target.value as TtsProvider,
                        }))
                      }
                    >
                      <option value="system">系统语音</option>
                      <option value="doubao">豆包 3.0</option>
                    </select>
                  </label>
                  {pendDesktop.tts_provider === "doubao" && (
                    <label>
                      默认音色
                      <select
                        className="grp-sel"
                        value={pendDesktop.doubao_default_voice}
                        onChange={(e) =>
                          setPendDesktop((d) => ({
                            ...d,
                            doubao_default_voice: e.target.value,
                          }))
                        }
                      >
                        {allVoices.map((v) => (
                          <option key={v.id} value={v.id}>
                            {v.label}
                          </option>
                        ))}
                      </select>
                    </label>
                  )}
                </div>
                {pendDesktop.tts_provider === "doubao" && (
                  <>
                    <div className="cfg-row">
                      <label>
                        API Key
                        <input
                          type={showDoubaoKey ? "text" : "password"}
                          className="input-text tts-key-input"
                          placeholder="X-Api-Key"
                          value={pendDesktop.doubao_api_key}
                          onChange={(e) =>
                            setPendDesktop((d) => ({
                              ...d,
                              doubao_api_key: e.target.value,
                            }))
                          }
                        />
                      </label>
                      <button
                        type="button"
                        className="btn quiet"
                        onClick={() => setShowDoubaoKey((v) => !v)}
                      >
                        {showDoubaoKey ? "隐藏" : "显示"}
                      </button>
                    </div>
                    <div className="cfg-row">
                      <input
                        type="text"
                        className="input-text tts-voice-id-input"
                        placeholder="新增音色 ID"
                        value={newVoiceId}
                        onChange={(e) => setNewVoiceId(e.target.value)}
                      />
                      <input
                        type="text"
                        className="input-text tts-voice-label-input"
                        placeholder="名称"
                        value={newVoiceLabel}
                        onChange={(e) => setNewVoiceLabel(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") {
                            e.preventDefault();
                            handleAddCustomVoice();
                          }
                        }}
                      />
                      <button type="button" className="btn" onClick={handleAddCustomVoice}>
                        添加音色
                      </button>
                    </div>
                    {(pendDesktop.doubao_custom_voices || []).length > 0 && (
                      <div className="tts-voice-chips">
                        {(pendDesktop.doubao_custom_voices || []).map((v) => (
                          <span key={v.id} className="tts-voice-chip" title={v.id}>
                            {v.label}
                            <button
                              type="button"
                              aria-label={`删除 ${v.label}`}
                              onClick={() => handleRemoveCustomVoice(v.id)}
                            >
                              ×
                            </button>
                          </span>
                        ))}
                      </div>
                    )}
                  </>
                )}
                <div className="cfg-row">
                  <label>
                    语速
                    <input
                      type="range"
                      min={0.8}
                      max={1.6}
                      step={0.1}
                      value={ttsRate}
                      onChange={(e) => setTtsRate(Number(e.target.value))}
                    />
                    <b className="val-mono">{Number(ttsRate).toFixed(1)}x</b>
                  </label>
                  <label>
                    音量
                    <input
                      type="range"
                      min={0}
                      max={100}
                      step={5}
                      value={ttsVolume}
                      onChange={(e) => setTtsVolume(Number(e.target.value))}
                    />
                    <b className="val-mono">{ttsVolume}%</b>
                  </label>
                  <button
                    type="button"
                    className="btn"
                    disabled={testingTts}
                    onClick={() => handleTestTts("谛听语音播报测试，当前语速正常")}
                  >
                    {testingTts ? "合成中…" : "测试语音"}
                  </button>
                </div>
              </div>
            </>
          )}
        </div>

        <footer>
          {appInfo && (
            <span className="info-foot" title={appInfo.data_dir}>
              v{appInfo.version}
              {appInfo.data_dir ? ` · ${appInfo.data_dir}` : ""}
            </span>
          )}
          <button type="button" className="btn" onClick={onClose}>
            取消
          </button>
          <button
            type="button"
            className="btn primary"
            disabled={saving}
            onClick={handleSaveAll}
          >
            {saving ? "保存中…" : "保存"}
          </button>
        </footer>
      </aside>
    </>
  );
}
