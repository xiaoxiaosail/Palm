import { useState } from "react";
import { FolderOpen, FolderSearch } from "lucide-react";
import { api, pickFolder, pickRunner, type Candidate } from "../api";
import { Button, useStore } from "../ui";
import logo from "../logo.svg";

function Pick({ title, text, value, found, searched, onPick, onBrowse }: {
  title: string;
  text: string;
  value: string | null;
  found: Candidate[];
  searched: boolean;
  onPick: (p: string) => void;
  onBrowse: () => void;
}) {
  return (
    <section className="panel">
      <h2>{title}</h2>
      <p className="soft">{text}</p>
      {found.map((c) => (
        <label key={c.path} className="choice">
          <input type="radio" name={title} checked={value === c.path} onChange={() => onPick(c.path)} />
          <span>
            <b className="path">{c.path}</b>
            <small>
              找到方式：{c.foundBy}
              {c.version ? `，版本 ${c.version}` : ""}
            </small>
          </span>
        </label>
      ))}
      {value && !found.some((c) => c.path === value) && <p className="path">{value}</p>}
      {searched && !found.length && !value && <p className="soft">没有找到。请自行选择。</p>}
      <Button icon={<FolderOpen size={16} />} onClick={onBrowse}>
        浏览
      </Button>
    </section>
  );
}

export function Setup() {
  const s = useStore();
  const [runner, setRunner] = useState(s.boot.settings.runnerExe);
  const [game, setGame] = useState(s.boot.settings.gameDir);
  const [found, setFound] = useState<{ games: Candidate[]; runners: Candidate[] } | null>(null);
  const [busy, setBusy] = useState(false);

  const search = async () => {
    setBusy(true);
    await s.attempt(async () => {
      const f = await api.findFolders();
      setFound(f);
      // Several installs can exist, so only a single match is chosen for the user.
      if (!runner && f.runners.length === 1) setRunner(f.runners[0].path);
      if (!game && f.games.length === 1) setGame(f.games[0].path);
    });
    setBusy(false);
  };
  const finish = async () => {
    const ok = await s.attempt(async () =>
      s.setBoot(await api.saveSettings({ ...s.boot.settings, runnerExe: runner, gameDir: game, onboarded: true })),
    );
    if (ok) await s.reload();
  };

  return (
    <div className="setup">
      <div className="intro">
        <img src={logo} alt="" width={92} height={92} />
        <h1>欢迎使用 Palm</h1>
        <p>
          Palm 不包含也不下载 GTA VI。请自备游戏文件，然后设置好文件夹，让 Palm 知道把模组
          安装到哪里。
        </p>
        <Button icon={<FolderSearch size={16} />} busy={busy} onClick={search}>
          {busy ? "正在搜索磁盘…" : "帮我查找文件夹"}
        </Button>
      </div>
      <div className="steps">
        <Pick
          title="运行器"
          text="模组会安装到这里。请选择 vodka.exe，或 Shadder 的 engine\shadder-v10-engine.exe。另一个可以稍后在「设置」中添加。"
          value={runner}
          searched={!!found}
          found={found?.runners ?? []}
          onPick={setRunner}
          onBrowse={() => void pickRunner().then((p) => p && setRunner(p))}
        />
        <Pick
          title="游戏文件夹"
          text="让 Palm 知道你的游戏版本。只有当你允许模组替换游戏文件时才会用到。"
          value={game}
          searched={!!found}
          found={found?.games ?? []}
          onPick={setGame}
          onBrowse={() => void pickFolder("选择你的 GTA VI 文件夹").then((p) => p && setGame(p))}
        />
        <div className="row end">
          {!runner && <span className="soft">没有设置 Vodka 文件夹时仍可浏览模组，但无法安装。</span>}
          <Button kind="main" onClick={finish}>
            {runner ? "开始使用 Palm" : "暂时跳过"}
          </Button>
        </div>
      </div>
    </div>
  );
}
