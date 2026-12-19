import { useEffect, useState } from "react";
import Markdown from "react-markdown";
import gfm from "remark-gfm";
import { ArrowLeft, ExternalLink } from "lucide-react";
import { ago, api, day, size, SOURCES, thumb, type ModInfo, type Release, type Report } from "../api";
import { byFeatured } from "./Discover";
import { Art, Button, Category, Empty, Fav, Findings, Get, Link, ModCard, Tabs, useStore, verdictLook, verdictText, VodkaTag } from "../ui";

const RAW: Record<string, (r: string) => string> = {
  github: (r) => `https://raw.githubusercontent.com/${r}/HEAD/`,
  codeberg: (r) => `https://codeberg.org/${r}/raw/HEAD/`,
  codefloe: (r) => `https://codefloe.com/${r}/raw/HEAD/`,
  gitlab: (r) => `https://gitlab.com/${r}/-/raw/HEAD/`,
};
const absolute = (url: string | undefined, base: string) => {
  try {
    return new URL(url ?? "", base).href;
  } catch {
    return "";
  }
};

/** Text written by mod authors: no HTML, links open in the browser, pictures go through the cache. */
function Text({ body, mod }: { body: string; mod: ModInfo }) {
  return (
    <div className="prose">
      <Markdown
        remarkPlugins={[gfm]}
        skipHtml
        components={{
          a: ({ href, children }) => {
            const url = absolute(href, `${mod.repoUrl}/blob/HEAD/`);
            return href?.startsWith("#") || !url.startsWith("https://") ? <span>{children}</span> : <Link url={url}>{children}</Link>;
          },
          img: ({ src, alt }) => {
            const url = absolute(typeof src === "string" ? src : "", RAW[mod.forge]?.(mod.repo) ?? "https://invalid/");
            return url ? <img src={thumb(url)} alt={alt ?? ""} loading="lazy" onError={(e) => (e.currentTarget.hidden = true)} /> : null;
          },
        }}
      >
        {body}
      </Markdown>
    </div>
  );
}

export function Details({ uid, onBack }: { uid: string; onBack: () => void }) {
  const s = useStore();
  const here = s.installed.find((i) => i.record.info.uid === uid);
  const listed = s.catalogue?.mods.find((m) => m.uid === uid);
  const mod = listed ?? here?.record.info;
  const repo = mod?.repo;
  /** Its page lists versions, but only a person may download there. */
  const byHand = !repo && mod?.source === "gta6mods";
  const [rels, setRels] = useState<Release[] | null>(null);
  const [relError, setRelError] = useState("");
  const [tag, setTag] = useState("");
  const [about, setAbout] = useState<string | null>(null);
  const [report, setReport] = useState<Report | null>(null);
  const [view, setView] = useState("about");

  useEffect(() => {
    if (!repo && !byHand) return setRels([]);
    api
      .releases(uid)
      .then((r) => {
        setRels(r);
        setTag((r.find((x) => !x.prerelease && x.assets.some((a) => !a.unusable)) ?? r[0])?.tag ?? "");
      })
      .catch((e) => setRelError(String(e)));
    if (!repo) return;
    api
      .readme(uid)
      .then(setAbout)
      .catch((e) => setAbout(`无法加载描述：${e}`));
  }, [uid, repo, byHand]);
  useEffect(() => void api.precheck(uid).then(setReport, () => {}), [uid, s.tick]);

  if (!mod)
    return (
      <Empty title="未找到该模组" text="它可能已被来源下架，或者列表仍在加载中。">
        <Button onClick={onBack}>返回</Button>
      </Empty>
    );
  const rel = rels?.find((r) => r.tag === tag);
  const busy = !!s.jobs[uid];
  const rest = (s.catalogue?.mods ?? []).filter((m) => m.uid !== uid).sort(byFeatured);
  const author = mod.author ? rest.filter((m) => m.author === mod.author).slice(0, 3) : [];
  const alike = ["other", "unsorted"].includes(mod.category) ? [] : rest.filter((m) => m.category === mod.category && !author.includes(m)).slice(0, 3);
  const watch = report?.findings.filter((f) => f.level === "warn" || f.level === "block").length;

  return (
    <div className="details">
      <Button kind="quiet" icon={<ArrowLeft size={16} />} onClick={onBack}>
        返回
      </Button>
      <div className="lead">
        <Art mod={mod} big />
        <div>
          <Category id={mod.category} />
          <h1>{mod.name}</h1>
          <p className="soft">作者：{mod.author || "未知"}</p>
          <p>{mod.summary || "作者没有填写简介。"}</p>
          <div className="row">
            <Get mod={mod} big />
            <Fav mod={mod} />
          </div>
          {report && (
            <p className={`health ${report.verdict} ${verdictLook(report)}`}>
              <span className={`dot ${verdictLook(report)}`} />
              {verdictText(report)}
            </p>
          )}
        </div>
      </div>
      <Tabs
        label="关于此模组"
        value={view}
        onChange={setView}
        items={[
          ["about", "描述"],
          ["versions", "版本与文件"],
          ["checks", "检查", watch],
        ]}
      />
      <div className="split">
        <section className="panel">
          {view === "versions" ? (
            relError ? (
              <p className="bad-text">{relError}</p>
            ) : !rels ? (
              <p className="soft">正在查询版本。</p>
            ) : !rel ? (
              <p className="soft">{repo ? "没有发布版本。" : byHand ? "该模组的页面上没有列出任何版本，文件在它的页面上。" : "它的文件在模组自己的页面上。"}</p>
            ) : (
              <>
                <div className="bar">
                  <select value={tag} onChange={(e) => setTag(e.target.value)} aria-label="版本">
                    {rels.map((r) => (
                      <option key={r.tag} value={r.tag}>
                        {r.tag}
                        {r.prerelease ? "（测试版）" : ""}
                      </option>
                    ))}
                  </select>
                  <small>发布于 {day(rel.at)}</small>
                </div>
                <ul className="assets">
                  {rel.assets.map((a) => (
                    <li key={a.name} className={a.unusable ? "off" : ""}>
                      <div>
                        <b className="path">{a.name}</b>
                        <small>{[a.size ? size(a.size) : "", a.unusable ?? ""].filter(Boolean).join(". ")}</small>
                      </div>
                      {!a.unusable && (
                        <Button
                          disabled={busy || !s.boot.runner}
                          onClick={() => s.install({ key: uid, name: mod.name, tag: rel.tag, asset: a.name })}
                        >
                          安装
                        </Button>
                      )}
                    </li>
                  ))}
                </ul>
                {byHand && (
                  <div className="row">
                    {rel === rels[0] ? (
                      <p className="soft">这是最新版本。</p>
                    ) : (
                      <>
                        <p className="soft">这是一个较旧的版本。GTA6-Mods.io 只链接最新文件，所以你可以查看此版本的说明，但无法安装它。</p>
                        <Button icon={<ExternalLink size={15} />} onClick={() => void s.attempt(() => api.openUrl(`${mod.page}#changelog`))}>
                          在页面上查看
                        </Button>
                      </>
                    )}
                  </div>
                )}
                {rel.notes && (
                  <>
                    <h2>更新内容</h2>
                    <Text body={rel.notes} mod={mod} />
                  </>
                )}
              </>
            )
          ) : view === "checks" ? (
            <>
              {report ? <Findings list={report.findings} /> : <p className="soft">正在检查。</p>}
              {mod.works.length > 0 && (
                <>
                  <h2>测试结果</h2>
                  <dl className="facts">
                    {mod.works.map((w) => (
                      <div key={w.build}>
                        <dt>{w.name || w.build}</dt>
                        <dd>
                          {w.n} 人中有 {w.yes} 人说可用
                        </dd>
                      </div>
                    ))}
                  </dl>
                </>
              )}
            </>
          ) : about === null && repo ? (
            <p className="soft">正在加载描述。</p>
          ) : about ? (
            <Text body={about} mod={mod} />
          ) : (
            <p className="soft">{repo ? "作者没有填写描述。" : "完整描述在模组的页面上。"}</p>
          )}
        </section>
        <aside className="panel">
          <dl className="facts">
            <dt>版本</dt>
            <dd>{here?.record.version ? `已安装 ${here.record.version}` : (rel?.tag ?? mod.version ?? "未知")}</dd>
            <dt>最近更新</dt>
            <dd>{ago(mod.updated)}</dd>
            <dt>许可证</dt>
            <dd>{mod.licence ?? "未注明"}</dd>
            <dt>来源</dt>
            <dd>{SOURCES[mod.source] ?? mod.source}</dd>
          </dl>
          <div className="row">
            {listed && <VodkaTag word={listed.vodka} />}
            {mod.archived && <span className="tag">已停止维护</span>}
          </div>
          <div className="row">
            {mod.page && (
              <Button icon={<ExternalLink size={15} />} onClick={() => void s.attempt(() => api.openUrl(mod.page))}>
                原页面
              </Button>
            )}
            {mod.repoUrl && mod.repoUrl !== mod.page && (
              <Button icon={<ExternalLink size={15} />} onClick={() => void s.attempt(() => api.openUrl(mod.repoUrl))}>
                仓库
              </Button>
            )}
            {mod.source === "link" && (
              <Button
                kind="quiet"
                onClick={() =>
                  void s.attempt(async () => {
                    await api.removeLink(uid);
                    await s.refreshCatalogue(false);
                    onBack();
                  })
                }
              >
                移除我的链接
              </Button>
            )}
          </div>
        </aside>
      </div>
      {[[`作者 ${mod.author} 的其他模组`, author] as const, ["相似模组", alike] as const].map(
        ([title, list]) =>
          list.length > 0 && (
            <section key={title}>
              <h2>{title}</h2>
              <div className="grid">
                {list.map((m) => (
                  <ModCard key={m.uid} mod={m} />
                ))}
              </div>
            </section>
          ),
      )}
    </div>
  );
}