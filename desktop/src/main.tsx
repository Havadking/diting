// 谛听桌面端前端入口

import React from "react";
import ReactDOM from "react-dom/client";
import "./styles/tokens.css";
import "./styles/layout.css";
import "./styles/feed.css";
import "./styles/drawers.css";
import { App } from "./App";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
