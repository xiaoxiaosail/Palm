import { useEffect, useState } from "react";
import Markdown from "react-markdown";
import { api, day, type Release } from "../api";
import { Modal, useStore } from "../ui";

const bare = (tag: string) => tag.replace(/^v/, "");
/** Releases up to 0.6.0 had their lines joined into one; split the points apart again. */
const tidy = (raw: string) => {
  const t = raw.replace(/\s*(?:Download \*\*Palm-setup\.exe\*\*|下载 \*\*Palm-setup\.exe\*\* 并运行即可安装。)[\s\S]*$/, "").trim();
  return t.includes("\n") ? t : t.replace(/ - (?=[A-Z"'`])/g, "\n- ");
};

/** What changed in Palm: the running version first, then older ones folded away. */
export function Notes({ onClose }: { onClose: () => void }) {
  const s = useStore();
  const [list, setList] = useState<Release[] | null>(null);
  const [error, setError] = useState("");
  useEffect(() => void api.palmNotes().then(setList, (e) => setError(String(e))), []);
  const now = list?.find((r) => bare(r.tag) === s.boot.version);
  const rest = list?.filter((r) => r !== now && !r.prerelease) ?? [];
  return (
    <Modal glass wide title={`Palm ${s.boot.version} 的新功能`} onClose={onClose}>
      {error && <p className="soft">Palm 无法加载更新日志：{error}</p>}
      {!list && !error && <p className="soft">加载中…</p>}
      {list && (
        <div className="notes">
          {now ? (
            <article>
              <small>{now.at ? day(now.at) : ""}</small>
              <Markdown>{tidy(now.notes) || "此版本没有更新说明。"}</Markdown>
            </article>
          ) : (
            <p className="soft">此版本暂时没有更新说明。</p>
          )}
          {rest.length > 0 && <h3>更早的版本</h3>}
          {rest.map((r) => (
            <details key={r.tag}>
              <summary>
                {r.tag}
                {r.at && <small> · {day(r.at)}</small>}
              </summary>
              <Markdown>{tidy(r.notes) || "没有说明。"}</Markdown>
            </details>
          ))}
        </div>
      )}
    </Modal>
  );
}
