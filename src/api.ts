// Types and calls that mirror src-tauri/src/app.rs.
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

export type Works = { build: string; name: string; yes: number; n: number; dev: boolean };
export type Word = { kind: "works" | "mixed" | "broken" | "early" | "author" | "none"; yes: number; total: number; text: string };
export type ModInfo = {
  uid: string;
  source: string;
  name: string;
  summary: string;
  author: string;
  category: string;
  version: string | null;
  updated: string | null;
  listed: string | null;
  stars: number;
  likes: number;
  licence: string | null;
  image: string | null;
  page: string;
  repoUrl: string;
  forge: string;
  repo: string;
  works: Works[];
  archived: boolean;
};
export type Listed = ModInfo & { vodka: Word };

export type Level = "pass" | "unknown" | "warn" | "block";
export type Finding = {
  level: Level;
  title: string;
  detail: string;
  risk: string;
  advice: string;
  files: string[];
  mods: string[];
  basis: "checked" | "testers" | "author" | "none";
  fix: string | null;
};
export type Verdict = "green" | "yellow" | "red";
export type Report = { verdict: Verdict; findings: Finding[] };

export type Vise = { version: string | null; targetBuild: string | null; enabled: boolean; hasVicehook: boolean };
export type Runner = {
  exe: string;
  dir: string;
  isVodka: boolean;
  /** Vodka, Shadder or the exe's own name. */
  name: string;
  dataDir: string | null;
  version: string | null;
  nativeDir: string;
  nativeDirs: string[];
  nativeDisabled: string | null;
  vise: Vise | null;
  vicehookNative: boolean;
  running: boolean;
  warnings: string[];
  /** A mod folder the user chose, not an official runner. */
  custom: boolean;
};
export type Settings = {
  runnerExe: string | null;
  modsDir: string | null;
  gameDir: string | null;
  downloadDir: string;
  onboarded: boolean;
  sourcesOff: string[];
  links: ModInfo[];
  accent: string;
  reduceMotion: boolean;
  sounds: boolean;
  startPage: string;
  refreshOnStart: boolean;
  backupDays: number;
  deleteAfterInstall: boolean;
  autoUpdate: boolean;
  launcherExe: string | null;
  saveCopies: boolean;
  favourites: string[];
  notes: Record<string, string>;
  seenCrash: number;
  targets: { exe: string; modsDir: string | null; launcherExe: string | null }[];
  /** Show the notice about game files each time Palm starts. */
  startupNotice: boolean;
};
/** A runner set up in Palm. The current one comes first. */
export type RunnerTarget = {
  exe: string;
  name: string;
  mods: number;
  current: boolean;
  dir: string | null;
  version: string | null;
  running: boolean;
  modsDir: string | null;
  saves: string | null;
  error: string | null;
  warnings: string[];
};
export type CopyItem = {
  id: string;
  name: string;
  version: string | null;
  there: string | null;
  add: number;
  replace: string[];
  same: number;
  keep: string[];
  skipped: [string, string][];
  blocked: string | null;
};
/** A runner's saves: how many slots, and when the game last saved. */
export type RunnerSaves = { exe: string; name: string; saves: { slots: number; last: string | null } | null };
export type Copied = { id: string; name: string; undoSet: string | null; error: string | null };
/** `direct` starts the game itself; otherwise the launcher only opens. */
export type Launcher = { path: string; name: string; direct: boolean };
export type SaveCopy = { id: string; at: string; why: string; by_hand: boolean; size: number };
export type ModSets = { sets: { name: string; active: boolean }[]; paused: boolean };
export type Suspect = { id: string | null; name: string; on: boolean };
export type Crash = { at: number; named: Suspect[]; newest: Suspect | null };
export type NewFile = { path: string; name: string; size: number; sure: boolean };
export type SourceInfo = { id: string; name: string; home: string; access: string; browsable: boolean; checked: string };
export type Boot = {
  settings: Settings;
  version: string;
  dataDir: string;
  runner: Runner | null;
  runnerError: string | null;
  launcher: Launcher | null;
  gameBuild: string | null;
  gameError: string | null;
  sources: SourceInfo[];
  notice: string | null;
  targets: RunnerTarget[];
  showNotes: boolean;
  /** The Windows account name, for the welcome on Home. */
  userName: string | null;
};
export type Candidate = { path: string; foundBy: string; version: string | null };
export type SourceState = { id: string; count: number; fetchedAt: number | null; stale: string | null; error: string | null };
export type Catalogue = { mods: Listed[]; sources: SourceState[] };
export type Asset = { name: string; url: string; size: number; sha256: string | null; unusable: string | null; recommended: boolean };
export type Release = { tag: string; notes: string; at: string | null; prerelease: boolean; assets: Asset[] };
export type Item = {
  id: string;
  info: ModInfo;
  version: string | null;
  file: string;
  path: string;
  sha256: string | null;
  size: number;
  received: number;
  state: "queued" | "active" | "paused" | "done" | "failed";
  error: string | null;
  speed: number;
  added: string;
};
export type Slot = "native" | "plugin" | "script";
export type PlannedFile = { src: string; root: string; rel: string; size: number; slot: Slot | null; keepExisting: boolean };
export type Place = "auto" | "native" | "plugin";
export type Plan = {
  files: PlannedFile[];
  variants: string[];
  /** The game's own archives this mod would replace, and whether the user agreed. */
  game: string[];
  replaceGame: boolean | null;
  variant: string | null;
  skipped: [string, string][];
  framework: string | null;
};
export type Review = {
  token: string;
  info: ModInfo;
  version: string | null;
  asset: string;
  plan: Plan;
  targets: string[];
  report: Report;
  installed: string | null;
};
export type RecFile = { path: string; sha256: string; slot: Slot | null; backup: string | null; game: boolean };
export type Rec = {
  id: string;
  info: ModInfo;
  version: string | null;
  asset: string;
  runnerDir: string;
  installedAt: string;
  updatedAt: string;
  files: RecFile[];
  needs: string[];
  adopted: boolean;
  report: Report | null;
};
export type Installed = { record: Rec; state: "on" | "off" | "partly" | "fixed" | "damaged"; health: Report; vodka: Word };
export type Preview = { remove: string[]; restore: string[]; changed: string[]; missing: string[]; kept: string[]; dependents: string[] };
export type Loose = { name: string; path: string; slot: Slot; enabled: boolean; size: number; shadowed: boolean; owner: string | null };
export type Backup = { id: string; label: string; at: string; files: { target: string; copy: string }[]; record: unknown };
export type Updates = { updates: Record<string, { tag: string; at: string | null }>; errors: string[] };
export type From = { download: string } | { file: string } | { page: { uid: string; path: string } };

export const api = {
  boot: () => invoke<Boot>("boot"),
  dismissNotice: () => invoke<void>("dismiss_notice"),
  saveSettings: (settings: Settings) => invoke<Boot>("save_settings", { settings }),
  forgetTarget: (exe: string) => invoke<Boot>("forget_target", { exe }),
  addTarget: (exe: string) => invoke<Boot>("add_target", { exe }),
  palmNotes: (fresh = false) => invoke<Release[]>("palm_notes", { fresh }),
  notesSeen: () => invoke<void>("notes_seen"),
  copyPreview: (from: string, to: string) => invoke<CopyItem[]>("copy_preview", { from, to }),
  copyMods: (from: string, to: string, ids: string[]) => invoke<Copied[]>("copy_mods", { from, to, ids }),
  runnerSaves: () => invoke<RunnerSaves[]>("runner_saves"),
  savesMissingMods: (from: string, to: string) => invoke<{ id: string; name: string }[]>("saves_missing_mods", { from, to }),
  importSaves: (from: string, to: string) => invoke<void>("import_saves", { from, to }),
  copyUndo: (to: string, done: Copied[]) => invoke<string[]>("copy_undo", { to, done }),
  findFolders: () => invoke<{ games: Candidate[]; runners: Candidate[] }>("find_folders"),
  catalogue: (fresh: boolean) => invoke<Catalogue>("catalogue", { fresh }),
  releases: (uid: string, fresh = false) => invoke<Release[]>("releases", { uid, fresh }),
  readme: (uid: string) => invoke<string>("readme", { uid }),
  precheck: (uid: string) => invoke<Report>("precheck", { uid }),
  addLink: (link: string) => invoke<Listed>("add_link", { link }),
  removeLink: (uid: string) => invoke<void>("remove_link", { uid }),
  /** Check listings that are new or changed; true when the catalogue should be read again. */
  verifyListings: () => invoke<boolean>("verify_listings"),
  /** Without a file name, the app picks the best one for Vodka. */
  download: (uid: string, tag?: string, asset?: string) =>
    invoke<{ id: string | null; manual: string | null }>("download", { uid, tag, asset }),
  downloads: () => invoke<Item[]>("list_downloads"),
  downloadAction: (id: string, action: "start" | "pause" | "cancel" | "clear" | "clear-files") =>
    invoke<void>("download_action", { id, action }),
  prepare: (from: From) => invoke<Review>("prepare", { from }),
  choose: (token: string, variant: string | null, place: Place, replaceGame: boolean | null) => invoke<Review>("choose", { token, variant, place, replaceGame }),
  discard: (token: string) => invoke<void>("discard", { token }),
  install: (token: string, accepted: boolean) => invoke<Rec>("install", { token, accepted }),
  installed: () => invoke<Installed[]>("installed"),
  /** These mods still work after the game changed version. */
  stillWorks: (ids: string[]) => invoke<void>("still_works", { ids }),
  uninstallPreview: (id: string) => invoke<Preview>("uninstall_preview", { id }),
  uninstall: (id: string, removeChanged: boolean) => invoke<string[]>("uninstall", { id, removeChanged }),
  setEnabled: (id: string, on: boolean) => invoke<void>("set_enabled", { id, on }),
  checkUpdates: () => invoke<Updates>("check_updates"),
  modFiles: () => invoke<Loose[]>("mod_files"),
  toggleFile: (path: string, on: boolean) => invoke<void>("toggle_file", { path, on }),
  toggleVise: (on: boolean) => invoke<void>("toggle_vise", { on }),
  adopt: (path: string) => invoke<Rec>("adopt", { path }),
  backups: () => invoke<Backup[]>("backups"),
  restore: (id: string) => invoke<void>("restore_backup", { id }),
  purge: (days: number) => invoke<number>("purge_backups", { days }),
  log: () => invoke<string>("log_tail"),
  diagnostics: () => invoke<string>("diagnostics"),
  clearCache: () => invoke<void>("clear_cache"),
  appUpdate: () => invoke<string | null>("app_update"),
  installAppUpdate: () => invoke<void>("app_update_install"),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  reveal: (path: string) => invoke<void>("reveal", { path }),
  startGame: () => invoke<void>("start_game"),
  saves: () => invoke<SaveCopy[]>("save_list"),
  /** False when nothing changed since the newest copy. */
  saveNow: () => invoke<boolean>("save_now"),
  restoreSave: (id: string) => invoke<void>("save_restore", { id }),
  forgetSave: (id: string) => invoke<void>("save_forget", { id }),
  modSets: () => invoke<ModSets>("mod_sets"),
  setAction: (action: "save" | "use" | "delete" | "off" | "back", name = "") => invoke<void>("set_action", { action, name }),
  lastCrash: () => invoke<Crash | null>("last_crash"),
  optionFiles: (id: string) => invoke<string[]>("options_list", { id }),
  readOptions: (id: string, path: string) => invoke<string>("options_read", { id, path }),
  writeOptions: (id: string, path: string, was: string, now: string) => invoke<void>("options_write", { id, path, was, now }),
  browserFiles: (uid: string, since: number) => invoke<NewFile[]>("browser_files", { uid, since }),
};

export const pickFolder = (title: string) => open({ directory: true, title }) as Promise<string | null>;
export const pickRunner = () =>
  open({ title: "选择 vodka.exe，或 Shadder 的 engine\\shadder-v10-engine.exe", filters: [{ name: "运行器", extensions: ["exe"] }] }) as Promise<string | null>;
export const pickLauncher = () =>
  open({ title: "选择你用来启动游戏的启动器", filters: [{ name: "程序", extensions: ["exe"] }] }) as Promise<string | null>;
export const MOD_FILES = ["zip", "rar", "7z", "asi", "dll", "luau", "rpf"];
export const pickMod = () =>
  open({
    title: "选择模组文件",
    filters: [{ name: "模组文件", extensions: MOD_FILES }],
  }) as Promise<string | null>;

/** Pictures load through the app, which caches them and checks they are pictures. */
export const thumb = (url: string) =>
  "http://thumb.localhost/?u=" + [...new TextEncoder().encode(url)].map((b) => b.toString(16).padStart(2, "0")).join("");

export const size = (n: number) =>
  n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(0)} KB` : n < 1073741824 ? `${(n / 1048576).toFixed(1)} MB` : `${(n / 1073741824).toFixed(2)} GB`;

export const day = (s: string | null) =>
  s ? new Date(s).toLocaleDateString("zh-CN", { day: "numeric", month: "short", year: "numeric" }) : "未知";

export const ago = (s: string | number | null) => {
  if (!s) return "未知";
  const sec = (Date.now() - (typeof s === "number" ? s * 1000 : Date.parse(s))) / 1000;
  const f = new Intl.RelativeTimeFormat("zh-CN", { numeric: "auto" });
  for (const [unit, n] of [["year", 31536000], ["month", 2592000], ["day", 86400], ["hour", 3600], ["minute", 60]] as const)
    if (sec >= n) return f.format(-Math.floor(sec / n), unit);
  return "刚刚";
};

export const CATEGORIES: Record<string, string> = {
  fixes: "修复",
  fun: "玩法",
  graphics: "画面",
  hooks: "加载器",
  menus: "修改器",
  multiplayer: "多人游戏",
  other: "其他",
  unsorted: "其他",
};
export const SOURCES: Record<string, string> = { portwatch: "PortWatch", github: "GitHub", gta6mods: "GTA6-Mods.io", link: "你的链接", file: "来自本机" };
export const VISE = "github:letilav0/vise";
