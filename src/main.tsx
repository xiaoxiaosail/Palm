import "@fontsource/barlow/400.css";
import "@fontsource/barlow/500.css";
import "@fontsource/barlow/600.css";
import "@fontsource/barlow-condensed/600.css";
import "@fontsource/barlow-condensed/700.css";
import "./style.css";
import { Component, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";

/** Without this, one faulty screen would leave an empty window. */
class Safe extends Component<{ children: ReactNode }, { error?: Error }> {
  state: { error?: Error } = {};
  static getDerivedStateFromError(error: Error) {
    return { error };
  }
  render() {
    if (!this.state.error) return this.props.children;
    return (
      <div className="fatal">
        <h1>此界面出错</h1>
        <p>你的模组不受影响。{String(this.state.error)}</p>
        <button type="button" className="btn main" onClick={() => location.reload()}>
          重新加载 Palm
        </button>
      </div>
    );
  }
}

createRoot(document.getElementById("root")!).render(
  <Safe>
    <App />
  </Safe>,
);
