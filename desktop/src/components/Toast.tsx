// 页面底部轻提示

export interface ToastMessage {
  text: string;
  kind?: "info" | "error";
}

export function Toast({ msg }: { msg: ToastMessage | null }) {
  if (!msg) return null;
  return (
    <div className={`toast${msg.kind === "error" ? " error" : ""}`} role="status">
      {msg.text}
    </div>
  );
}
