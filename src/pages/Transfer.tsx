import { useEffect, useState } from "react";
import { ArrowLeftRight } from "lucide-react";
import { api, type Copied, type CopyItem } from "../api";
import { Button, Modal, useStore } from "../ui";

const count = (n: number, _one: string) => `${n} 个`;

/** What copying one mod will do, in a line. */
function sum(i: CopyItem) {
  const parts = [
    i.add && `新增 ${count(i.add, "file")}文件`,
    i.replace.length && `替换 ${count(i.replace.length, "file")}文件`,
    i.same && `${count(i.same, "file")}文件完全相同`,
    i.keep.length && `保留 ${count(i.keep.length, "setting")}设置`,
  ].filter(Boolean);
  return parts.join("，") || "无需更改";
}

/** Copy the mods Palm tracks in one runner into another, such as Vodka into Shadder. */
export function Transfer({ onClose, start }: { onClose: () => void; start?: { from: string; to: string } }) {
  const s = useStore();
  const targets = s.boot.targets;
  const [from, setFrom] = useState(start?.from ?? targets[0]?.exe ?? "");
  const [to, setTo] = useState(start?.to ?? targets[1]?.exe ?? "");
  const [items, setItems] = useState<CopyItem[] | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<Copied[] | null>(null);
  const [error, setError] = useState("");
  const name = (exe: string) => targets.find((t) => t.exe === exe)?.name ?? exe;

  useEffect(() => {
    setItems(null);
    setError("");
    api.copyPreview(from, to).then(
      (list) => {
        setItems(list);
        setPicked(new Set(list.filter((i) => !i.blocked).map((i) => i.id)));
      },
      (e) => setError(String(e)),
    );
  }, [from, to]);

  const copy = async () => {
    setBusy(true);
    setError("");
    try {
      const out = await api.copyMods(from, to, [...picked]);
      setDone(out);
      await s.reload();
    } catch (e) {
      setError(String(e));
    }
    setBusy(false);
  };
  const undo = async () => {
    setBusy(true);
    try {
      const failed = await api.copyUndo(to, done!);
      s.toast(failed.length ? `已撤销，但以下除外：${failed.join("；")}` : `${name(to)} 已恢复原样`);
      await s.reload();
      onClose();
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  };

  const ok = done?.filter((d) => !d.error) ?? [];
  const failed = done?.filter((d) => d.error) ?? [];
  return (
    <Modal
      wide
      title={done ? "复制完成" : `复制模组到 ${name(to)}`}
      onClose={onClose}
      locked={busy}
      foot={
        done ? (
          <>
            {ok.length > 0 && (
              <Button busy={busy} onClick={undo}>
                撤销复制
              </Button>
            )}
            <Button kind="main" disabled={busy} onClick={onClose}>
              完成
            </Button>
          </>
        ) : (
          <>
            <Button onClick={onClose} disabled={busy}>
              取消
            </Button>
            <Button kind="main" busy={busy} disabled={!picked.size} onClick={copy}>
              复制 {count(picked.size, "mod")}模组
            </Button>
          </>
        )
      }
    >
      {error && (
        <p className="bad-text" role="alert">
          {error}
        </p>
      )}
      {done ? (
        <>
          <p>
            已复制 {count(ok.length, "mod")}模组到 {name(to)}。撤销会还原所有被替换的文件，并移除新增的文件。
          </p>
          {failed.length > 0 && (
            <ul className="paths">
              {failed.map((f) => (
                <li key={f.id} className="bad-text">
                  {f.name}: {f.error}
                </li>
              ))}
            </ul>
          )}
        </>
      ) : (
        <>
          {targets.length > 2 && (
            <div className="row">
              <select value={from} onChange={(e) => setFrom(e.target.value)} aria-label="复制来源">
                {targets.filter((t) => t.exe !== to).map((t) => (
                  <option key={t.exe} value={t.exe}>
                    从 {t.name}
                  </option>
                ))}
              </select>
              <select value={to} onChange={(e) => setTo(e.target.value)} aria-label="复制目标">
                {targets.filter((t) => t.exe !== from).map((t) => (
                  <option key={t.exe} value={t.exe}>
                    到 {t.name}
                  </option>
                ))}
              </select>
            </div>
          )}
          <div className="row">
            <p className="soft">
              从 {name(from)} 复制到 {name(to)}。Palm 会备份每个被替换的文件，保留 {name(to)} 中已有的设置，并且从不
              复制存档或日志。
            </p>
            <Button kind="quiet" icon={<ArrowLeftRight size={15} />} disabled={busy} onClick={() => (setFrom(to), setTo(from))}>
              反过来
            </Button>
          </div>
          {items === null && !error && <p className="soft">正在比较两个文件夹…</p>}
          {items?.length === 0 && <p>Palm 在 {name(from)} 中还没有跟踪任何模组。</p>}
          {items && items.length > 0 && (
            <ul className="mods tight">
              {items.map((i) => (
                <li key={i.id} className={`mod ${i.blocked ? "dim" : ""}`}>
                  <div className="line">
                    <label className="check">
                      <input
                        type="checkbox"
                        disabled={!!i.blocked || busy}
                        checked={picked.has(i.id)}
                        onChange={(e) => {
                          const next = new Set(picked);
                          if (e.target.checked) next.add(i.id);
                          else next.delete(i.id);
                          setPicked(next);
                        }}
                      />
                      <span className="who">
                        <b>{i.name}</b>
                        <small>
                          {[i.version, i.there && `${name(to)} 中已有 ${i.there}`, i.blocked ?? sum(i)].filter(Boolean).join(" · ")}
                        </small>
                      </span>
                    </label>
                  </div>
                  {(i.replace.length > 0 || i.keep.length > 0 || i.skipped.length > 0) && (
                    <details>
                      <summary>涉及的文件</summary>
                      {i.replace.length > 0 && (
                        <>
                          <p className="soft">将被替换（先备份）：</p>
                          <ul className="paths">{i.replace.map((p) => <li key={p}>{p}</li>)}</ul>
                        </>
                      )}
                      {i.keep.length > 0 && (
                        <>
                          <p className="soft">保留设置（保持 {name(to)} 中的原样）：</p>
                          <ul className="paths">{i.keep.map((p) => <li key={p}>{p}</li>)}</ul>
                        </>
                      )}
                      {i.skipped.length > 0 && (
                        <>
                          <p className="soft">未复制：</p>
                          <ul className="paths">
                            {i.skipped.map(([p, why]) => (
                              <li key={p}>
                                {p}. {why}
                              </li>
                            ))}
                          </ul>
                        </>
                      )}
                    </details>
                  )}
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </Modal>
  );
}
