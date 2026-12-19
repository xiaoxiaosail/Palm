// One click from "Install" to installed: download, check, place the files. It stops only
// when the user has something to decide.
import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, VISE, type From, type Item, type Review } from "./api";
import { play } from "./sound";

export type Job = { phase: "start" | "download" | "verify" | "ask" | "install" | "done"; pct: number };
export type Target = { key: string; name: string; tag?: string; asset?: string; from?: From };
export type Ask = { name: string; review?: Review; manual?: string; uid?: string; answer: (a: Answer) => void };
/** Go on with this review, get VISE or another mod it needs first, use a file the user downloaded, or stop. */
export type Answer = { token: string } | { path: string } | { dep: string; name: string } | "vise" | null;

class Cancelled extends Error {}

export function useInstaller(onInstalled: (name: string) => Promise<void>, fail: (text: string) => void) {
  const [jobs, setJobs] = useState<Record<string, Job>>({});
  const [asks, setAsks] = useState<Ask[]>([]);
  const running = useRef(new Set<string>());
  const waiting = useRef(new Map<string, { key: string; ok: () => void; no: (e: Error) => void }>());

  const set = useCallback((key: string, job: Job | null) => {
    setJobs(({ [key]: _, ...rest }) => (job ? { ...rest, [key]: job } : rest));
  }, []);

  /** Feed every change of the download list through here. */
  const onDownloads = useCallback(
    (items: Item[]) => {
      for (const [id, w] of waiting.current) {
        const i = items.find((x) => x.id === id);
        if (i && i.state !== "done" && i.state !== "failed") {
          set(w.key, { phase: "download", pct: i.size ? Math.min(1, i.received / i.size) : 0 });
          continue;
        }
        waiting.current.delete(id);
        if (!i) w.no(new Cancelled());
        else if (i.state === "failed") w.no(new Error(i.error ?? "下载失败"));
        else w.ok();
      }
    },
    [set],
  );

  useEffect(() => {
    const off = listen<{ done: number; total: number }>("progress", (e) =>
      // Only one change runs at a time, so this always belongs to the mod being installed.
      setJobs((all) =>
        Object.fromEntries(
          Object.entries(all).map(([k, j]) => [k, j.phase === "install" ? { ...j, pct: e.payload.done / Math.max(1, e.payload.total) } : j]),
        ),
      ),
    );
    return () => void off.then((f) => f());
  }, []);

  const ask = useCallback(
    (a: Omit<Ask, "answer">) =>
      new Promise<Answer>((resolve) => {
        play("warn");
        const full: Ask = {
          ...a,
          answer: (x) => {
            setAsks((all) => all.filter((y) => y !== full));
            resolve(x);
          },
        };
        setAsks((all) => [...all, full]);
      }),
    [],
  );

  const install = useCallback(
    async (t: Target): Promise<boolean> => {
      if (running.current.has(t.key)) return false;
      running.current.add(t.key);
      let token = "";
      try {
        set(t.key, { phase: "start", pct: 0 });
        let from = t.from;
        if (!from) {
          const d = await api.download(t.key, t.tag, t.asset);
          if (!d.id) {
            set(t.key, { phase: "ask", pct: 1 });
            const a = await ask({ name: t.name, manual: d.manual ?? "", uid: t.key });
            if (!a || a === "vise" || !("path" in a)) return false;
            from = { page: { uid: t.key, path: a.path } };
          } else {
            const id = d.id;
            await new Promise<void>((ok, no) => {
              waiting.current.set(id, { key: t.key, ok, no });
              // It may have finished before anyone was listening.
              void api.downloads().then(onDownloads, no);
            });
            from = { download: id };
          }
        }
        set(t.key, { phase: "verify", pct: 1 });
        let review = await api.prepare(from);
        token = review.token;
        let accepted = false;
        while (review.report.verdict !== "green" && !accepted) {
          set(t.key, { phase: "ask", pct: 1 });
          const a = await ask({ name: t.name, review });
          if (!a) return false;
          if (a === "vise" || "dep" in a) {
            if (!(await install(a === "vise" ? { key: VISE, name: "VISE" } : { key: a.dep, name: a.name }))) return false;
            set(t.key, { phase: "verify", pct: 1 });
            review = await api.choose(token, review.plan.variant, "auto", review.plan.replaceGame);
          } else accepted = true;
        }
        set(t.key, { phase: "install", pct: 0 });
        await api.install(token, accepted);
        token = "";
        play("done");
        set(t.key, { phase: "done", pct: 1 });
        await onInstalled(t.name);
        await new Promise((r) => setTimeout(r, 1600));
        return true;
      } catch (e) {
        if (!(e instanceof Cancelled)) {
          play("warn");
          fail(`${t.name}: ${e instanceof Error ? e.message : String(e)}`);
        }
        return false;
      } finally {
        if (token) void api.discard(token);
        running.current.delete(t.key);
        set(t.key, null);
      }
    },
    [ask, fail, onDownloads, onInstalled, set],
  );

  return { jobs, ask: asks[0] as Ask | undefined, install, onDownloads };
}
