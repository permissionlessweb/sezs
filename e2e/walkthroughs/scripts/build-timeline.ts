import {execFileSync} from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import {fileURLToPath} from "node:url";
import {parse as parseYaml} from "yaml";
import type {Scene, SceneLayout, Timeline} from "../src/types";

const here = path.dirname(fileURLToPath(import.meta.url));
const pkgRoot = path.resolve(here, "..");
const repoRoot = path.resolve(pkgRoot, "../..");
const FPS = 30;
const MIN_STEP_SECONDS = 7;
const MIN_TITLE_SECONDS = 5;

type VideoSlot = {
  id: string;
  type: string;
  source_device?: string;
  path: string;
  status: "captured" | "placeholder" | string;
  duration_seconds?: number;
};

type NarrationStep = {
  id: string;
  role?: "intro" | "step" | "outro";
  narration_ste: string;
  on_screen_action?: string;
  flow_node?: string | null;
  estimated_speech_seconds?: number;
  video_slots?: VideoSlot[];
  audio_render?: {tts_path?: string | null; human_path?: string | null};
  gap?: string | null;
  status?: string;
};

type NarrationGuide = {
  id: string;
  title: string;
  audience?: string;
  steps: NarrationStep[];
};

function argValue(flag: string): string | undefined {
  const prefix = `${flag}=`;
  const found = process.argv.find((a) => a.startsWith(prefix));
  if (found) {
    return found.slice(prefix.length);
  }
  const idx = process.argv.indexOf(flag);
  if (idx >= 0 && process.argv[idx + 1] && !process.argv[idx + 1].startsWith("-")) {
    return process.argv[idx + 1];
  }
  return undefined;
}

function exists(file: string | null | undefined): file is string {
  return Boolean(file && fs.existsSync(file));
}

function probeDurationSeconds(file: string): number | null {
  try {
    const out = execFileSync(
      "ffprobe",
      ["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", file],
      {encoding: "utf8"},
    ).trim();
    const n = Number(out);
    return Number.isFinite(n) && n > 0 ? n : null;
  } catch {
    return null;
  }
}

function convertAudio(src: string, dest: string): string {
  fs.mkdirSync(path.dirname(dest), {recursive: true});
  if (fs.existsSync(dest) && fs.statSync(dest).mtimeMs >= fs.statSync(src).mtimeMs) {
    return dest;
  }
  execFileSync("ffmpeg", ["-y", "-i", src, "-ac", "1", "-ar", "44100", "-c:a", "pcm_s16le", dest], {
    stdio: "ignore",
  });
  return dest;
}

function repoPath(rel: string | null | undefined): string | null {
  if (!rel) {
    return null;
  }
  return path.resolve(repoRoot, rel);
}

function publicAudioPath(guideId: string, stepId: string): string {
  return path.join(pkgRoot, "public", "audio-cache", guideId, `${stepId}.wav`);
}

function resolveAudio(guide: NarrationGuide, step: NarrationStep): {abs: string | null; publicSrc: string | null; seconds: number | null} {
  const human = repoPath(step.audio_render?.human_path ?? null);
  const tts = repoPath(step.audio_render?.tts_path ?? null);
  const src = exists(human) ? human : exists(tts) ? tts : null;
  if (!src) {
    return {abs: null, publicSrc: null, seconds: null};
  }
  const dest = publicAudioPath(guide.id, step.id);
  convertAudio(src, dest);
  return {
    abs: dest,
    publicSrc: `audio-cache/${guide.id}/${step.id}.wav`,
    seconds: probeDurationSeconds(dest),
  };
}

function isCapturedStill(slot: VideoSlot): boolean {
  if (slot.status !== "captured") {
    return false;
  }
  if (slot.type === "title-card") {
    return false;
  }
  const abs = repoPath(slot.path);
  return exists(abs);
}

function isDesktopSlot(slot: VideoSlot): boolean {
  return (slot.source_device ?? "").includes("desktop") || slot.path.includes("desktop");
}

function isPhoneSlot(slot: VideoSlot): boolean {
  const dev = slot.source_device ?? "";
  return (
    dev.includes("mobile") ||
    dev.includes("phone") ||
    slot.type === "mobile-wallet-capture" ||
    slot.type === "device-camera" ||
    slot.path.includes("mobile")
  );
}

function publicShot(slot: VideoSlot): string {
  const rel = slot.path.replace(/^docs\/guides\/shots\//, "");
  return `shots/${rel}`;
}

function layoutFor(step: NarrationStep, desktop: VideoSlot | undefined, phone: VideoSlot | undefined): SceneLayout {
  if (step.role === "outro") {
    return "endcard";
  }
  if (desktop && phone) {
    return "combo";
  }
  if (desktop) {
    return "desktop";
  }
  if (phone) {
    return "phone";
  }
  if (step.role === "intro") {
    return "title";
  }
  return "placeholder";
}

function durationFrames(role: NarrationStep["role"], speech: number): number {
  const min = role === "intro" || role === "outro" ? MIN_TITLE_SECONDS : MIN_STEP_SECONDS;
  return Math.max(1, Math.round(Math.max(speech, min) * FPS));
}

const FEATURE_PILLS: Record<string, string[]> = {
  install: ["Zafu", "Phone wallet", "Keys", "Sign in"],
  "usher-check-in": ["Guest ticket", "Door camera", "Authorize", "Admit"],
};

function flowSvgFor(guide: NarrationGuide): string {
  // The guide YAML points at the surface .mmd; the render uses its .svg.
  const declared = (guide as NarrationGuide & { flow_graph?: string }).flow_graph;
  if (declared && declared.startsWith("docs/flows/surfaces/")) {
    return `flows/${declared.slice("docs/flows/surfaces/".length).replace(/\.mmd$/, ".svg")}`;
  }
  return `flows/${guide.id}.svg`;
}

function allGuides(): string[] {
  const dir = path.join(repoRoot, "docs/guides/narration");
  return fs
    .readdirSync(dir)
    .filter((f) => f.endsWith(".yaml") && f !== "ste-lexicon.yaml")
    .map((f) => f.replace(/\.yaml$/, ""))
    .sort();
}

function pillsFor(guide: NarrationGuide): string[] {
  return FEATURE_PILLS[guide.id] ?? ["Speak-Ez Sessions"];
}

function outroCta(guide: NarrationGuide): string {
  const outro = guide.steps.find((s) => s.role === "outro");
  return outro?.narration_ste?.replace(/\s+/g, " ").trim() ?? "Let's continue.";
}

function buildTimeline(guide: NarrationGuide): Timeline {
  const scenes: Scene[] = [];
  let cursor = 0;
  for (const step of guide.steps) {
    const slots = step.video_slots ?? [];
    const captured = slots.filter(isCapturedStill);
    const desktop = captured.find(isDesktopSlot);
    const phone = captured.find(isPhoneSlot);
    const audio = resolveAudio(guide, step);
    const speech = audio.seconds ?? step.estimated_speech_seconds ?? MIN_STEP_SECONDS;
    const durationInFrames = durationFrames(step.role, speech);
    const layout = layoutFor(step, desktop, phone);
    const action = (step.on_screen_action ?? "").trim();
    scenes.push({
      id: step.id,
      role: step.role ?? "step",
      startFrame: cursor,
      durationInFrames,
      title: guide.title,
      subtitle: step.narration_ste.replace(/\s+/g, " ").trim(),
      action,
      flowNode: step.flow_node ?? null,
      layout,
      desktopSrc: desktop ? publicShot(desktop) : null,
      phoneSrc: phone ? publicShot(phone) : null,
      audioSrc: audio.publicSrc,
      callout: action && layout !== "title" && layout !== "endcard" ? action : null,
      placeholderLabel: layout === "placeholder" || layout === "title" ? `${guide.id} · ${step.id}` : null,
      gap: step.gap ?? null,
    });
    cursor += durationInFrames;
  }
  return {
    guideId: guide.id,
    title: guide.title,
    audience: guide.audience ?? "",
    durationInFrames: Math.max(cursor, FPS),
    fps: FPS,
    flowSvgSrc: flowSvgFor(guide),
    featurePills: pillsFor(guide),
    cta: outroCta(guide),
    scenes,
  };
}

function loadGuide(guideId: string): NarrationGuide {
  const file = path.join(repoRoot, "docs/guides/narration", `${guideId}.yaml`);
  if (!fs.existsSync(file)) {
    throw new Error(`No narration file at ${file}`);
  }
  const guide = parseYaml(fs.readFileSync(file, "utf8")) as NarrationGuide;
  if (!guide?.id || !Array.isArray(guide.steps)) {
    throw new Error(`Invalid narration YAML: ${file}`);
  }
  return guide;
}

const requested = argValue("--guide") ?? argValue("-g") ?? "all";
const ids = requested === "all" ? allGuides() : [requested];
const outDir = path.join(pkgRoot, "public", "timelines");
fs.mkdirSync(outDir, {recursive: true});

const written: string[] = [];
for (const id of ids) {
  const timeline = buildTimeline(loadGuide(id));
  const out = path.join(outDir, `${id}.json`);
  fs.writeFileSync(out, JSON.stringify(timeline, null, 2) + "\n");
  written.push(id);
  const seconds = (timeline.durationInFrames / FPS).toFixed(1);
  console.log(`Wrote ${path.relative(repoRoot, out)} (${timeline.scenes.length} scenes, ${seconds}s)`);
}

// Register every timeline as a Remotion composition without hand-editing Root.
const ident = (id: string) => `t_${id.replace(/[^a-zA-Z0-9_]/g, "_")}`;
const gen = [
  "// Generated by scripts/build-timeline.ts. Do not edit.",
  'import type {Timeline} from "./types";',
  ...written.map((id) => `import ${ident(id)} from "../public/timelines/${id}.json";`),
  "",
  "export const timelines: Record<string, Timeline> = {",
  ...written.map((id) => `  ${JSON.stringify(id)}: ${ident(id)} as unknown as Timeline,`),
  "};",
  "",
  "export const GUIDE_IDS = Object.keys(timelines);",
  "",
].join("\n");
fs.writeFileSync(path.join(pkgRoot, "src", "timelines.generated.ts"), gen);
console.log(`Registered ${written.length} composition(s) in src/timelines.generated.ts`);
