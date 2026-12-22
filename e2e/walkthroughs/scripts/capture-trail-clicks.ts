/**
 * Playwright stub: record click coordinates and timestamps per trail step.
 *
 * Dry-run (default) writes the JSON schema with empty events, sourced from
 * the narration YAML. It does not open a browser and will not touch the
 * running walkthrough on 127.0.0.1:3051.
 *
 * To record later:
 *   SEZS_BASE_URL=http://127.0.0.1:3051 pnpm capture-stub -- --guide=registration-and-purchase --record
 *
 * Coordinates are normalized 0-1 within the viewport, for Cursor + Callout.
 */
import fs from "node:fs";
import path from "node:path";
import {fileURLToPath} from "node:url";
import {parse as parseYaml} from "yaml";

const here = path.dirname(fileURLToPath(import.meta.url));
const pkgRoot = path.resolve(here, "..");
const repoRoot = path.resolve(pkgRoot, "../..");

type Event = {
  t_ms: number;
  type: "move" | "click";
  x: number;
  y: number;
  button?: "left" | "right";
  selector?: string | null;
};

type CaptureFile = {
  schema_version: "1.0.0";
  guide_id: string;
  base_url: string | null;
  recorded_at: string | null;
  trail: string | null;
  viewport: {width: number; height: number};
  steps: {step_id: string; trail_step: string | null; events: Event[]}[];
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

const guideId = argValue("--guide") ?? "registration-and-purchase";
const shouldRecord = process.argv.includes("--record");
const baseUrl = process.env.SEZS_BASE_URL ?? "http://127.0.0.1:3051";
const yamlPath = path.join(repoRoot, "docs/guides/narration", `${guideId}.yaml`);
if (!fs.existsSync(yamlPath)) {
  throw new Error(`No narration file at ${yamlPath}`);
}

const guide = parseYaml(fs.readFileSync(yamlPath, "utf8")) as {
  id: string;
  steps: {id: string; trail_step?: string | null}[];
};

const doc: CaptureFile = {
  schema_version: "1.0.0",
  guide_id: guide.id,
  base_url: shouldRecord ? baseUrl : null,
  recorded_at: shouldRecord ? new Date().toISOString() : null,
  trail: null,
  viewport: {width: 1440, height: 900},
  steps: guide.steps.map((step) => ({
    step_id: step.id,
    trail_step: step.trail_step ?? null,
    events: [],
  })),
};

if (shouldRecord) {
  console.error(
    "Recording is not implemented in this stub. Pass no --record to write the empty schema.\n" +
      "A later pass should attach Playwright page.click / mousemove listeners, " +
      `using SEZS_BASE_URL (currently ${baseUrl}) on loopback only.`,
  );
  process.exit(2);
}

const outDir = path.join(pkgRoot, "captures");
fs.mkdirSync(outDir, {recursive: true});
const out = path.join(outDir, `${guideId}.clicks.json`);
fs.writeFileSync(out, JSON.stringify(doc, null, 2) + "\n");
console.log(`Wrote dry-run click track ${path.relative(repoRoot, out)}`);
