// 配图缩略图条（收起最多 4 张带 +N，展开最多 9 张，走本地协议代理）

import React, { useState } from "react";

interface ThumbProps {
  url: string;
  imageUrl: (remoteUrl: string) => string;
  onOpen: () => void;
  onImageLoad?: () => void;
}

function Thumb({ url, imageUrl, onOpen, onImageLoad }: ThumbProps) {
  const [bad, setBad] = useState(false);
  const [retry, setRetry] = useState(0);

  if (bad) {
    return (
      <button
        type="button"
        className="im-bad"
        title="点击重试"
        onClick={(e) => {
          e.stopPropagation();
          setBad(false);
          setRetry((r) => r + 1);
        }}
      >
        图片未加载
      </button>
    );
  }

  const src = imageUrl(url);
  return (
    <button
      type="button"
      className="im"
      title="查看大图"
      onClick={(e) => {
        e.stopPropagation();
        onOpen();
      }}
    >
      <img
        key={retry}
        src={src}
        alt=""
        loading="lazy"
        decoding="async"
        onLoad={onImageLoad}
        onError={() => setBad(true)}
      />
    </button>
  );
}

export interface ImageStripProps {
  images: string[];
  open: boolean;
  imageUrl: (remoteUrl: string) => string;
  onOpen: (images: string[], index: number) => void;
  onImageLoad?: () => void;
}

export const ImageStrip = React.memo(function ImageStrip({
  images,
  open,
  imageUrl,
  onOpen,
  onImageLoad,
}: ImageStripProps) {
  if (!images || !images.length) return null;

  const limit = open ? 9 : 4;
  const shown = images.slice(0, limit);
  const rest = images.length - shown.length;

  return (
    <div className="imgs">
      {shown.map((u, i) => (
        <span className="imwrap" key={`${u}-${i}`}>
          <Thumb
            url={u}
            imageUrl={imageUrl}
            onOpen={() => onOpen(images, i)}
            onImageLoad={onImageLoad}
          />
          {rest > 0 && i === shown.length - 1 && <span className="im-more">+{rest}</span>}
        </span>
      ))}
    </div>
  );
});
