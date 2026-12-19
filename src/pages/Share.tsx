import { useState } from "react";
import { Copy } from "lucide-react";
import { Button, Modal, Tabs, useStore } from "../ui";

const tidy = (u: string) =>
  u
    .toLowerCase()
    .replace(/[).,;]+$/, "")
    .replace(/\/+$/, "")
    .replace(/\.git$/, "");

/** A plain text list of mods: names and links, nothing about this PC. */
export function Share({ onClose }: { onClose: () => void }) {
  const s = useStore();
  const [view, setView] = useState("mine");
  const [text, setText] = useState("");
  const linked = s.installed.map((i) => i.record).filter((r) => r.info.repoUrl || r.info.page);
  const mine = ["Palm 模组列表", ...linked.map((r) => [r.info.name, r.version, r.info.repoUrl || r.info.page].filter(Boolean).join("  "))].join("\n");

  const links = [...new Set((text.match(/https:\/\/\S+/g) ?? []).map(tidy))];
  const found = links.map((l) => s.catalogue?.mods.find((m) => [m.repoUrl, m.page].some((u) => u && tidy(u) === l)));
  const known = [...new Map(found.flatMap((m) => (m ? [[m.uid, m] as const] : []))).values()];
  const unknown = links.filter((_, i) => !found[i]);
  const fresh = known.filter((m) => !s.installed.some((i) => i.record.info.uid === m.uid) && !s.jobs[m.uid]);

  return (
    <Modal
      title="分享模组列表"
      onClose={onClose}
      foot={
        view === "mine" ? (
          <Button
            kind="main"
            icon={<Copy size={15} />}
            disabled={!linked.length}
            onClick={() => void s.attempt(() => navigator.clipboard.writeText(mine), "已复制模组列表")}
          >
            复制列表
          </Button>
        ) : (
          <Button
            kind="main"
            disabled={!fresh.length || !s.boot.runner || s.boot.runner.running}
            onClick={() => {
              fresh.forEach((m) => s.install({ key: m.uid, name: m.name }));
              onClose();
            }}
          >
            安装 {fresh.length || ""} 个模组
          </Button>
        )
      }
    >
      <Tabs
        label="模组列表"
        value={view}
        onChange={setView}
        items={[
          ["mine", "我的列表"],
          ["paste", "使用列表"],
        ]}
      />
      {view === "mine" ? (
        <>
          <pre className="log listing">{linked.length ? mine : "已安装的模组都没有可分享的链接。"}</pre>
          {linked.length < s.installed.length && (
            <p className="soft">有 {s.installed.length - linked.length} 个因 Palm 没有链接而未包含。</p>
          )}
        </>
      ) : (
        <>
          <textarea
            className="edit small"
            spellCheck={false}
            autoFocus
            aria-label="模组列表"
            placeholder="粘贴别人发给你的列表"
            value={text}
            onChange={(e) => setText(e.target.value)}
          />
          {links.length > 0 && (
            <p>
              {fresh.length ? `将安装：${fresh.map((m) => m.name).join("、")}。` : "没有新东西可以安装。"}
              {known.length > fresh.length && ` 已存在 ${known.length - fresh.length} 个。`}
            </p>
          )}
          {unknown.length > 0 && (
            <div>
              <p className="soft">不在「发现」中，Palm 会跳过以下内容：</p>
              <ul className="paths">
                {unknown.map((u) => (
                  <li key={u}>{u}</li>
                ))}
              </ul>
            </div>
          )}
          <p className="soft">Palm 会安装每个模组的最新版本，并进行与平常相同的检查。</p>
        </>
      )}
    </Modal>
  );
}
