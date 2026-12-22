// 配图灯箱（支持左右切换、Esc 关闭、加载失败重试）

import React, { useEffect, useState } from "react";
import { Icons } from "./Icons";

export interface LightboxState {
  images: string[];
  index: number;
}

export interface LightboxProps {
  state: LightboxState;
  imageUrl: (remoteUrl: string) => string;
  onClose: () => void;
  onIndex: (index: number) => void;
}

export function Lightbox({ state, imageUrl, onClose, onIndex }: LightboxProps) {
  const { images, index } = state;
  const total = images.length;
  const [bad, setBad] = useState(false);
  const [retry, setRetry] = useState(0);

  useEffect(() => {
    setBad(false);
    setRetry(0);
  }, [index, images]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
      else if (e.key === "ArrowLeft" && index > 0) onIndex(index - 1);
      else if (e.key === "ArrowRight" && index < total - 1) onIndex(index + 1);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [index, total, onClose, onIndex]);

  const stop = (e: React.MouseEvent) => e.stopPropagation();

  return (
    <div
      className="lightbox"
      role="dialog"
      aria-modal="true"
      aria-label="配图大图"
      onClick={onClose}
    >
      <button
        type="button"
        className="lightbox-x"
        title="关闭 (Esc)"
        onClick={(e) => {
          stop(e);
          onClose();
        }}
      >
        {Icons.x}
      </button>

      {index > 0 && (
        <button
          type="button"
          className="lightbox-nav prev"
          title="上一张"
          onClick={(e) => {
            stop(e);
            onIndex(index - 1);
          }}
        >
          {Icons.left}
        </button>
      )}

      {bad ? (
        <div className="lightbox-bad" onClick={stop}>
          <div>图片未加载</div>
          <button
            type="button"
            className="btn"
            onClick={() => {
              setBad(false);
              setRetry((r) => r + 1);
            }}
          >
            重试
          </button>
        </div>
      ) : (
        <img
          key={`${images[index]}-${retry}`}
          className="lightbox-img"
          src={imageUrl(images[index])}
          alt=""
          onClick={stop}
          onError={() => setBad(true)}
        />
      )}

      {index < total - 1 && (
        <button
          type="button"
          className="lightbox-nav next"
          title="下一张"
          onClick={(e) => {
            stop(e);
            onIndex(index + 1);
          }}
        >
          {Icons.right}
        </button>
      )}

      <div className="lightbox-cnt">
        {index + 1} / {total}
      </div>
    </div>
  );
}
