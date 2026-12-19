import { FolderOpen, Pause, Play, RotateCcw, X } from "lucide-react";
import { ago, api, size, type Item } from "../api";
import { Art, Button, Empty, Head, Tabs, useStore } from "../ui";

function left(i: Item) {
  if (!i.speed || !i.size) return "";
  const s = Math.ceil((i.size - i.received) / i.speed);
  return s < 60 ? `，还剩 ${s} 秒` : `，还剩 ${Math.ceil(s / 60)} 分钟`;
}

function Row({ i }: { i: Item }) {
  const s = useStore();
  const act = (a: "start" | "pause" | "cancel") => void s.attempt(() => api.downloadAction(i.id, a));
  const pct = i.size ? Math.min(100, (i.received / i.size) * 100) : 0;
  const done = i.state === "done";
  const here = s.installed.some((m) => m.record.info.uid === i.info.uid && m.record.version === i.version);
  const status = {
    queued: "等待中",
    active: `${size(i.received)} / ${i.size ? size(i.size) : "未知大小"}，${size(i.speed)}/s${left(i)}`,
    paused: `已暂停（${size(i.received)} / ${size(i.size)}）`,
    done: `${size(i.size)}，${ago(i.added)}${i.sha256 ? "，校验和一致" : ""}`,
    failed: i.error ?? "失败",
  }[i.state];
  return (
    <li className="mod">
      <div className="line">
        <Art mod={i.info} />
        <div className="who">
          <b>
            {i.info.name} {i.version}
          </b>
          <small className="path">{i.file}</small>
          {!done && i.state !== "failed" && <progress max={100} value={pct} aria-label={`${i.info.name} 下载进度`} />}
          <small className={i.state === "failed" ? "bad-text" : ""}>{status}</small>
        </div>
        {i.state === "active" && (
          <Button icon={<Pause size={15} />} onClick={() => act("pause")}>
            暂停
          </Button>
        )}
        {i.state === "paused" && (
          <Button icon={<Play size={15} />} onClick={() => act("start")}>
            继续
          </Button>
        )}
        {i.state === "failed" && (
          <Button icon={<RotateCcw size={15} />} onClick={() => act("start")}>
            重试
          </Button>
        )}
        {done && (
          <>
            <Button
              kind={here ? "plain" : "main"}
              disabled={!!s.jobs[i.info.uid] || !s.boot.runner}
              onClick={() => s.install({ key: i.info.uid, name: i.info.name, from: { download: i.id } })}>
              {here ? "重新安装" : "安装"}
            </Button>
            <Button icon={<FolderOpen size={15} />} onClick={() => void s.attempt(() => api.reveal(i.path))}>
              显示文件
            </Button>
          </>
        )}
        <button
          type="button"
          className="icon"
          aria-label={`${done ? "从列表移除" : "取消"}：${i.info.name}`}
          title={done ? "从列表移除，文件保留。" : "取消并删除已下载的内容"}
          onClick={() => act("cancel")}
        >
          <X size={17} />
        </button>
      </div>
    </li>
  );
}

export function Downloads() {
  const s = useStore();
  const view = s.views.downloads ?? "all";
  const parts: [id: string, name: string, list: Item[]][] = [
    ["active", "进行中", s.items.filter((i) => i.state !== "done" && i.state !== "failed")],
    ["failed", "失败", s.items.filter((i) => i.state === "failed")],
    ["done", "已完成", s.items.filter((i) => i.state === "done")],
  ];
  const [active, failed, done] = parts.map((p) => p[2]);
  const going = active.filter((i) => i.state !== "paused");
  const paused = active.filter((i) => i.state === "paused");
  const shown = parts.filter(([id, , list]) => list.length && (view === "all" || view === id));
  const each = (list: Item[], a: "start" | "pause") => void s.attempt(() => Promise.all(list.map((i) => api.downloadAction(i.id, a))));
  return (
    <>
      <Head title="下载">
        {going.length > 1 && (
          <Button icon={<Pause size={15} />} onClick={() => each(going, "pause")}>
            全部暂停
          </Button>
        )}
        {paused.length > 1 && (
          <Button icon={<Play size={15} />} onClick={() => each(paused, "start")}>
            全部继续
          </Button>
        )}
        {failed.length > 1 && (
          <Button icon={<RotateCcw size={15} />} onClick={() => each(failed, "start")}>
            全部重试
          </Button>
        )}
        {done.length > 0 && <Button onClick={() => void s.attempt(() => api.downloadAction("", "clear"))}>清除已完成</Button>}
        <Button icon={<FolderOpen size={16} />} onClick={() => void s.attempt(() => api.reveal(s.boot.settings.downloadDir))}>
          打开文件夹
        </Button>
      </Head>
      <Tabs
        label="显示"
        value={view}
        onChange={(v) => s.setView("downloads", v)}
        items={[["all", "全部", s.items.length], ...parts.map(([id, name, list]) => [id, name, list.length] as [string, string, number])]}
      />
      {!s.items.length ? (
        <Empty title="没有下载任务" text="Palm 下载的内容会显示在这里。">
          <Button kind="main" onClick={() => s.go("discover")}>
            发现模组
          </Button>
        </Empty>
      ) : (
        !shown.length && <Empty title="这里什么也没有" text="没有处于此状态的下载。" />
      )}
      {shown.map(([id, name, list]) => (
        <section key={id}>
          {view === "all" && <h2>{name}</h2>}
          <ul className="mods">
            {list.map((i) => (
              <Row key={i.id} i={i} />
            ))}
          </ul>
        </section>
      ))}
    </>
  );
}