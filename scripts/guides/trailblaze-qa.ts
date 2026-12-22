#!/usr/bin/env -S node --disable-warning=MODULE_TYPELESS_PACKAGE_JSON
/**
 * One Trailblaze recipe -> three outputs: functional replay, visual-model
 * critique, recorded walkthrough + timestamped guide transcript.
 *
 *   bun scripts/guides/trailblaze-qa.ts --guide registration-and-purchase [--video]
 *       [--critique on|off] [--viewport desktop|mobile|both] [--staff]
 *       [--prompt-dir trails/critique] [--prompt-overlay checkout-payment]
 *       [--write-docs-transcript | --no-docs-transcript]
 *   bun scripts/guides/trailblaze-qa.ts --guide email-sign-in --dry-run
 *
 * Input:  trails/guides/<guide>/recipe.trail.yaml (unified Trailblaze trail;
 *         SEZs annotations under flat config.metadata `sezs.*` keys or nested
 *         `config.metadata.sezs`, positional per step).
 * Hands:  the recipe is lowered to the guide-trail shape and replayed by the
 *         existing CDP runner, scripts/guides/trail-run.mjs (no JVM needed).
 * Eyes:   each checkpoint still is sent to an OpenAI-compatible vision model
 *         (VLM_BASE_URL, default loopback llama-swap) with a modular prompt
 *         composed from trails/critique/base-rubric.md + viewport/focus overlays.
 *         Unreachable model or unparseable answer fails closed.
 * Docs:   stills land in docs/guides/shots/<guide>/ and narration slots are
 *         marked captured exactly as trail-capture.py does; raw video is
 *         docs/guides/video/<guide>-trail.mp4; docs/guides/narration/transcripts/<guide>.md
 *         matches scripts/guides/transcript.py byte-for-byte, and the timestamped
 *         QA transcript lands in e2e-artifacts/trails/<guide>-transcript.md.
 *
 * Exit: 0 pass, 1 functional failure or critique blocker, 2 bad recipe/usage.
 */
import { createHash } from 'node:crypto'
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, relative, resolve } from 'node:path'

const META = import.meta as ImportMeta & { dirname: string; main?: boolean }
const ROOT = resolve(META.dirname, '../..')
const RUNNER = join(ROOT, 'scripts/guides/trail-run.mjs')
export const DEFAULT_PROMPT_DIR = join(ROOT, 'trails/critique')

// ------------------------------------------------------------------ types

type Json = null | boolean | number | string | Json[] | { [k: string]: Json }
type Obj = { [k: string]: Json }

export type Viewport = 'desktop' | 'mobile'
const VIEWPORTS: readonly Viewport[] = ['desktop', 'mobile']

/** An action in the existing guide-trail shape (scripts/guides/trail-run.mjs). */
export type GuideAction =
  | { goto: string } | { click: string } | { fill: { selector: string; value: string } }
  | { press: string } | { waitFor: string } | { waitText: string } | { waitMs: number }
  | { scroll: string } | { pay: { rail: string } }

export interface RecipeStep {
  id: string
  intent: string
  requires: string[]
  critique: string | null
  focus: string[]
  actions: GuideAction[]
}

export interface Recipe {
  guide: string
  title: string
  viewports: Viewport[]
  steps: RecipeStep[]
}

export class RecipeError extends Error {}

// ------------------------------------------------------------------ parsing

const isObj = (v: Json | undefined): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v)

function obj(v: Json | undefined, at: string): Obj {
  if (!isObj(v)) throw new RecipeError(`${at}: expected a mapping`)
  return v
}
function list(v: Json | undefined, at: string): Json[] {
  if (!Array.isArray(v)) throw new RecipeError(`${at}: expected a list`)
  return v
}
function str(v: Json | undefined, at: string): string {
  if (typeof v === 'string' && v.trim() !== '') return v
  if (typeof v === 'number') return String(v)
  throw new RecipeError(`${at}: expected a non-empty string`)
}
function keysOnly(o: Obj, allowed: readonly string[], at: string): void {
  const extra = Object.keys(o).filter((k) => !allowed.includes(k))
  if (extra.length) throw new RecipeError(`${at}: unknown key(s) ${extra.join(', ')}`)
}

/** YAML through the pipeline's PyYAML, so every guide tool reads YAML the same way. */
export function loadYaml(text: string): Json {
  const out = execFileSync('python3', ['-c', 'import sys,yaml,json; json.dump(yaml.safe_load(sys.stdin), sys.stdout)'], {
    input: text, maxBuffer: 8 * 1024 * 1024,
  })
  return JSON.parse(out.toString()) as Json
}

/** Strip a `css=` prefix from a Trailblaze web ref. */
function css(ref: Json | undefined, at: string): string {
  const s = str(ref, at)
  return s.startsWith('css=') ? s.slice(4) : s
}

/** Lower one recorded Trailblaze web tool call to a guide-trail action. */
function lowerTool(tool: Json, at: string): GuideAction {
  const t = obj(tool, at)
  const entries = Object.entries(t)
  const [name, rawArgs] = entries.length === 1 ? entries[0] ?? ['', null] : ['', null]
  if (!name) throw new RecipeError(`${at}: a tool call is one mapping with exactly one tool name`)
  const args = rawArgs === null ? {} : obj(rawArgs, `${at}.${name}`)
  const where = `${at}.${name}`
  switch (name) {
    case 'web_navigate': {
      keysOnly(args, ['url', 'reasoning'], where)
      const url = str(args.url, `${where}.url`)
      return { goto: url.replace(/^https?:\/\/127\.0\.0\.1:\d+/, '') || '/' }
    }
    case 'web_click':
      keysOnly(args, ['ref', 'reasoning'], where)
      return { click: css(args.ref, `${where}.ref`) }
    case 'web_type':
      keysOnly(args, ['ref', 'text', 'clearFirst', 'reasoning'], where)
      return { fill: { selector: css(args.ref, `${where}.ref`), value: str(args.text, `${where}.text`) } }
    case 'web_pressKey':
      keysOnly(args, ['key', 'reasoning'], where)
      return { press: str(args.key, `${where}.key`) }
    case 'web_verifyElementVisible':
      keysOnly(args, ['ref', 'reasoning'], where)
      return { waitFor: css(args.ref, `${where}.ref`) }
    case 'web_verifyValue': {
      keysOnly(args, ['ref', 'expected', 'type', 'reasoning'], where)
      if (args.ref !== undefined && args.ref !== 'body') throw new RecipeError(`${where}.ref: only body text checks lower to waitText`)
      if (args.type !== undefined && args.type !== 'TEXT') throw new RecipeError(`${where}.type: only TEXT lowers to waitText`)
      return { waitText: str(args.expected, `${where}.expected`) }
    }
    case 'web_wait': {
      keysOnly(args, ['seconds', 'reasoning'], where)
      const s = Number(args.seconds ?? 1)
      if (!Number.isFinite(s) || s < 0) throw new RecipeError(`${where}.seconds: expected a number`)
      return { waitMs: Math.round(s * 1000) }
    }
    case 'web_scroll': {
      keysOnly(args, ['direction', 'amount', 'reasoning'], where)
      const d = args.direction ?? 'DOWN'
      if (d !== 'UP' && d !== 'DOWN') throw new RecipeError(`${where}.direction: only UP/DOWN lower to scroll top/bottom`)
      return { scroll: d === 'UP' ? 'top' : 'bottom' }
    }
    case 'sezs_scrollTo':
      keysOnly(args, ['target'], where)
      return { scroll: str(args.target, `${where}.target`).replace(/^css=/, '') }
    case 'sezs_pay':
      keysOnly(args, ['rail'], where)
      return { pay: { rail: str(args.rail, `${where}.rail`) } }
    default:
      throw new RecipeError(`${where}: unsupported tool`)
  }
}

const csv = (v: Json | undefined): string[] => {
  if (typeof v === 'string') return v.split(',').map((s) => s.trim()).filter(Boolean)
  if (Array.isArray(v)) return v.map((x, i) => str(x, `list[${i}]`).trim()).filter(Boolean)
  return []
}

interface ParsedStepNote {
  id: string
  requires: string[]
  critique: string | null
  focus: string[]
}

interface ParsedMeta {
  guide: string
  viewports: Viewport[]
  notes: ParsedStepNote[]
}

function parseViewports(raw: Json | undefined, at: string): Viewport[] {
  if (raw === undefined) return [...VIEWPORTS]
  const parsed = csv(raw).map((v) => {
    if (v !== 'desktop' && v !== 'mobile') throw new RecipeError(`${at}: unknown viewport ${v}`)
    return v
  })
  if (parsed.length === 0) throw new RecipeError(`${at}: expected at least one viewport`)
  return parsed
}

/**
 * Parse SEZs metadata from either:
 *  - flat string keys (`sezs.guide`, `sezs.viewports`, `sezs.step.<i>.{id,requires,critique,focus}`)
 *    for full compatibility with Trailblaze pins that enforce Map<String, String> metadata, OR
 *  - nested `config.metadata.sezs` mapping (legacy).
 */
function parseSezsMeta(metadata: Obj, trailLen: number): ParsedMeta {
  const flatKeys = Object.keys(metadata).filter((k) => k.startsWith('sezs.'))
  if (flatKeys.length > 0 && metadata.sezs !== undefined) {
    throw new RecipeError('config.metadata: use either flat sezs.* keys or nested sezs mapping, not both')
  }
  if (flatKeys.length > 0) {
    const stepMap = new Map<number, Record<string, Json>>()
    for (const k of flatKeys) {
      if (k === 'sezs.guide' || k === 'sezs.viewports') continue
      const m = /^sezs\.step\.(\d+)\.(id|requires|critique|focus)$/.exec(k)
      if (!m) throw new RecipeError(`config.metadata.${k}: unknown flat sezs metadata key`)
      const idx = Number(m[1])
      const field = m[2] ?? ''
      const rec = stepMap.get(idx) ?? {}
      rec[field] = metadata[k] ?? null
      stepMap.set(idx, rec)
    }
    const guide = str(metadata['sezs.guide'], 'config.metadata.sezs.guide')
    const viewports = parseViewports(metadata['sezs.viewports'], 'config.metadata.sezs.viewports')
    if (stepMap.size !== trailLen) {
      throw new RecipeError(`config.metadata has ${stepMap.size} sezs.step.* entries but trail has ${trailLen}; annotations are positional`)
    }
    const notes: ParsedStepNote[] = []
    for (let i = 0; i < trailLen; i++) {
      const rec = stepMap.get(i)
      if (!rec) throw new RecipeError(`config.metadata.sezs.step.${i}.id: missing positional step annotation`)
      notes.push({
        id: str(rec.id, `config.metadata.sezs.step.${i}.id`),
        requires: csv(rec.requires),
        critique: rec.critique === undefined ? null : str(rec.critique, `config.metadata.sezs.step.${i}.critique`),
        focus: csv(rec.focus),
      })
    }
    return { guide, viewports, notes }
  }

  const meta = obj(metadata.sezs, 'config.metadata.sezs')
  keysOnly(meta, ['guide', 'viewports', 'steps'], 'config.metadata.sezs')
  const guide = str(meta.guide, 'config.metadata.sezs.guide')
  const viewports = parseViewports(meta.viewports, 'config.metadata.sezs.viewports')
  const rawNotes = list(meta.steps, 'config.metadata.sezs.steps')
  if (rawNotes.length !== trailLen) {
    throw new RecipeError(`config.metadata.sezs.steps has ${rawNotes.length} entries but trail has ${trailLen}; annotations are positional`)
  }
  const notes = rawNotes.map((raw, i): ParsedStepNote => {
    const n = obj(raw, `config.metadata.sezs.steps[${i}]`)
    keysOnly(n, ['id', 'requires', 'critique', 'focus'], `config.metadata.sezs.steps[${i}]`)
    return {
      id: str(n.id, `config.metadata.sezs.steps[${i}].id`),
      requires: csv(n.requires),
      critique: n.critique === undefined ? null : str(n.critique, `config.metadata.sezs.steps[${i}].critique`),
      focus: csv(n.focus),
    }
  })
  return { guide, viewports, notes }
}

export function parseRecipe(doc: Json): Recipe {
  const root = obj(doc, 'recipe')
  keysOnly(root, ['config', 'trailhead', 'trail'], 'recipe')
  if (root.trailhead !== undefined) throw new RecipeError('recipe.trailhead: not supported; put the bootstrap in the first step')
  const config = obj(root.config, 'config')
  const metadata = obj(config.metadata, 'config.metadata')
  const trail = list(root.trail, 'trail')
  const { guide, viewports, notes } = parseSezsMeta(metadata, trail.length)
  const title = typeof config.description === 'string' ? config.description : guide
  const seen = new Set<string>()
  const steps = trail.map((raw, i): RecipeStep => {
    const at = `trail[${i}]`
    const item = obj(raw, at)
    keysOnly(item, ['step', 'recording'], at)
    const intent = str(item.step, `${at}.step`)
    const rec = obj(item.recording, `${at}.recording`)
    keysOnly(rec, ['web'], `${at}.recording`)
    const tools = list(rec.web, `${at}.recording.web`)
    if (tools.length === 0) throw new RecipeError(`${at}.recording.web: expected at least one tool call`)
    const note = notes[i]!
    if (seen.has(note.id)) throw new RecipeError(`${at}: duplicate step id ${note.id}`)
    seen.add(note.id)
    return {
      id: note.id,
      intent,
      requires: note.requires,
      critique: note.critique,
      focus: note.focus,
      actions: tools.map((t, j) => lowerTool(t, `${at}.recording.web[${j}]`)),
    }
  })
  return { guide, title, viewports, steps }
}

/** Lower a parsed recipe to the guide-trail object scripts/guides/trail-run.mjs expects. */
export function toGuideTrail(recipe: Recipe): {
  guide: string
  title: string
  steps: { id: string; requires?: string[]; actions: GuideAction[] }[]
} {
  return {
    guide: recipe.guide,
    title: recipe.title,
    steps: recipe.steps.map((s) => ({
      id: s.id,
      ...(s.requires.length ? { requires: s.requires } : {}),
      actions: s.actions,
    })),
  }
}

// ------------------------------------------------------------------ visual critique

export type CritiqueCheck = 'clipping' | 'overlap' | 'contrast' | 'overflow' | 'parity'
export type Severity = 'minor' | 'major' | 'blocker'
export interface Finding { check: CritiqueCheck; severity: Severity; note: string }

/** Discriminated union: every outcome has one explicit branch; parse, never coerce. */
export type CritiqueVerdict =
  | { kind: 'pass'; findings: Finding[] }
  | { kind: 'warn'; findings: Finding[] }
  | { kind: 'block'; findings: Finding[]; reason: string }
  | { kind: 'unavailable'; reason: string }

const CHECKS: readonly CritiqueCheck[] = ['clipping', 'overlap', 'contrast', 'overflow', 'parity']
const SEVERITIES: readonly Severity[] = ['minor', 'major', 'blocker']
const isCheck = (v: unknown): v is CritiqueCheck => typeof v === 'string' && (CHECKS as readonly string[]).includes(v)
const isSeverity = (v: unknown): v is Severity => typeof v === 'string' && (SEVERITIES as readonly string[]).includes(v)

/** Parse raw model text into a CritiqueVerdict. Unparseable output fails closed as `unavailable`. */
export function parseVerdict(text: string): CritiqueVerdict {
  const start = text.indexOf('{')
  const end = text.lastIndexOf('}')
  if (start === -1 || end <= start) return { kind: 'unavailable', reason: 'model answer contained no JSON object' }
  let raw: unknown
  try { raw = JSON.parse(text.slice(start, end + 1)) } catch { return { kind: 'unavailable', reason: 'model answer is not valid JSON' } }
  if (typeof raw !== 'object' || raw === null) return { kind: 'unavailable', reason: 'model answer is not an object' }
  const o = raw as Record<string, unknown>
  const declared = o.verdict
  if (declared !== 'pass' && declared !== 'warn' && declared !== 'block') return { kind: 'unavailable', reason: 'verdict must be pass|warn|block' }
  if (!Array.isArray(o.findings)) return { kind: 'unavailable', reason: 'findings must be a list' }
  const findings: Finding[] = []
  for (const f of o.findings as unknown[]) {
    if (typeof f !== 'object' || f === null) return { kind: 'unavailable', reason: 'finding is not an object' }
    const g = f as Record<string, unknown>
    if (!isCheck(g.check) || !isSeverity(g.severity) || typeof g.note !== 'string') {
      return { kind: 'unavailable', reason: 'finding needs check in rubric, severity minor|major|blocker, and a note' }
    }
    findings.push({ check: g.check, severity: g.severity, note: g.note })
  }
  const blockers = findings.filter((f) => f.severity === 'blocker')
  if (declared === 'block' || blockers.length) {
    return { kind: 'block', findings, reason: blockers.map((f) => `${f.check}: ${f.note}`).join('; ') || 'model declared block' }
  }
  if (declared === 'warn' || findings.some((f) => f.severity === 'major')) return { kind: 'warn', findings }
  return { kind: 'pass', findings }
}

export const verdictFails = (v: CritiqueVerdict): boolean => v.kind === 'block' || v.kind === 'unavailable'

export interface PromptBundle {
  prompt: string
  basePath: string
  overlays: string[]
  hash: string
}

export interface PromptOptions {
  promptDir?: string
  viewport?: Viewport
  focusTags?: readonly string[]
  extraOverlays?: readonly string[]
}

function sanitizeOverlayName(name: string): string {
  const clean = name.trim().replace(/\.md$/i, '')
  if (!/^[a-z0-9][a-z0-9_-]*$/i.test(clean)) {
    throw new RecipeError(`invalid critique overlay name: ${name}`)
  }
  return clean
}

/**
 * Compose the VLM critique prompt from externalized markdown files:
 *   <promptDir>/base-rubric.md
 *   + optional auto overlay `mobile-390` when viewport === 'mobile'
 *   + checkpoint focus overlays (`focusTags`)
 *   + CLI override overlays (`extraOverlays`)
 * Returns the composed text, overlay list, and a deterministic 16-hex SHA-256 hash.
 */
export function loadCritiquePrompt(opts: PromptOptions = {}): PromptBundle {
  const dir = resolve(opts.promptDir ?? DEFAULT_PROMPT_DIR)
  const basePath = join(dir, 'base-rubric.md')
  if (!existsSync(basePath)) throw new RecipeError(`missing critique base rubric at ${basePath}`)
  const sections: string[] = [readFileSync(basePath, 'utf8').trim()]
  const overlays: string[] = []
  const seen = new Set<string>()
  const overlayDir = join(dir, 'overlays')

  const appendOverlay = (rawName: string, required: boolean) => {
    const name = sanitizeOverlayName(rawName)
    if (seen.has(name)) return
    const p = join(overlayDir, `${name}.md`)
    if (!existsSync(p)) {
      if (required) throw new RecipeError(`missing critique overlay '${name}' at ${p}`)
      return
    }
    seen.add(name)
    overlays.push(name)
    sections.push(readFileSync(p, 'utf8').trim())
  }

  if (opts.viewport === 'mobile') appendOverlay('mobile-390', false)
  for (const tag of opts.focusTags ?? []) appendOverlay(tag, true)
  for (const extra of opts.extraOverlays ?? []) appendOverlay(extra, true)

  const prompt = sections.join('\n\n')
  const hash = createHash('sha256').update(prompt).digest('hex').slice(0, 16)
  return { prompt, basePath, overlays, hash }
}

export interface VisionEndpoint { baseUrl: string; model: string; allowNonLoopback: boolean }

export function visionEndpoint(env: Record<string, string | undefined>): VisionEndpoint {
  return {
    baseUrl: (env.VLM_BASE_URL ?? 'http://127.0.0.1:8790/v1').replace(/\/$/, ''),
    model: env.VLM_MODEL ?? 'qwen2-vl',
    allowNonLoopback: env.VLM_ALLOW_NON_LOOPBACK === '1',
  }
}

const isLoopback = (url: string): boolean => {
  try { return ['127.0.0.1', 'localhost', '[::1]'].includes(new URL(url).hostname) } catch { return false }
}

export async function critiqueImage(
  ep: VisionEndpoint,
  png: Buffer,
  checkpoint: string,
  timeoutMs = 60_000,
  bundle?: PromptBundle,
): Promise<CritiqueVerdict> {
  if (!ep.allowNonLoopback && !isLoopback(ep.baseUrl)) {
    return { kind: 'unavailable', reason: `${ep.baseUrl} is not loopback (set VLM_ALLOW_NON_LOOPBACK=1 to permit)` }
  }
  const activePrompt = bundle ?? loadCritiquePrompt()
  try {
    const res = await fetch(`${ep.baseUrl}/chat/completions`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', ...(process.env.VLM_API_KEY ? { authorization: `Bearer ${process.env.VLM_API_KEY}` } : {}) },
      body: JSON.stringify({
        model: ep.model,
        temperature: 0,
        messages: [{
          role: 'user',
          content: [
            { type: 'text', text: `${activePrompt.prompt}\n\nCheckpoint: ${checkpoint}` },
            { type: 'image_url', image_url: { url: `data:image/png;base64,${png.toString('base64')}` } },
          ],
        }],
      }),
      signal: AbortSignal.timeout(timeoutMs),
    })
    if (!res.ok) return { kind: 'unavailable', reason: `vision endpoint answered ${res.status}` }
    const body = (await res.json()) as { choices?: { message?: { content?: unknown } }[] }
    const content = body.choices?.[0]?.message?.content
    if (typeof content !== 'string') return { kind: 'unavailable', reason: 'vision endpoint returned no text' }
    return parseVerdict(content)
  } catch (e) {
    return { kind: 'unavailable', reason: `vision endpoint unreachable: ${e instanceof Error ? e.message : String(e)}` }
  }
}

// ------------------------------------------------------------------ transcript

export interface NarrationStep {
  id: string
  role: string
  text: string
  action: string
  route: string | null
  gap: string | null
  producerNote: string | null
  seconds: number
}

export interface Narration {
  title: string
  audience: string | null
  producerNote: string | null
  wpm: number
  steps: NarrationStep[]
}

export function parseNarration(doc: Json): Narration {
  const d = obj(doc, 'narration')
  const timing = isObj(d.timing) ? d.timing : {}
  return {
    title: str(d.title, 'narration.title'),
    audience: typeof d.audience === 'string' && d.audience.length > 0 ? d.audience : null,
    producerNote: typeof d.producer_note === 'string' && d.producer_note.length > 0 ? d.producer_note : null,
    wpm: typeof timing.words_per_minute === 'number' ? timing.words_per_minute : 140,
    steps: list(d.steps, 'narration.steps').map((s, i) => {
      const o = obj(s, `narration.steps[${i}]`)
      const ui = isObj(o.expected_ui) ? o.expected_ui : {}
      return {
        id: str(o.id, `narration.steps[${i}].id`),
        role: typeof o.role === 'string' ? o.role : 'step',
        text: typeof o.narration_ste === 'string' ? o.narration_ste.split(/\s+/).filter(Boolean).join(' ') : '',
        action: typeof o.on_screen_action === 'string' ? o.on_screen_action : '',
        route: typeof ui.route === 'string' && ui.route.length > 0 ? ui.route : null,
        gap: typeof o.gap === 'string' && o.gap.length > 0 ? o.gap : null,
        producerNote: typeof o.producer_note === 'string' && o.producer_note.length > 0 ? o.producer_note : null,
        seconds: Number(o.estimated_speech_seconds ?? 0) || 0,
      }
    }),
  }
}

export type StepStatus = 'ok' | 'skip' | 'fail'
export interface TraceStep { id: string; status: StepStatus; ms: number; reason?: string }

const clock = (s: number): string => `${String(Math.floor(s / 60)).padStart(2, '0')}:${(s % 60).toFixed(1).padStart(4, '0')}`

/**
 * Exact byte-for-byte parity with scripts/guides/transcript.py for
 * docs/guides/narration/transcripts/<guide>.md.
 */
export function renderDocsTranscript(n: Narration): string {
  const lines = [`# ${n.title}`, '']
  if (n.audience) lines.push(`_Audience: ${n.audience}_`, '')
  if (n.producerNote) lines.push(`> Producer: ${n.producerNote}`, '')
  let total = 0
  for (const s of n.steps) {
    total += s.seconds
    lines.push(`## ${s.id}  (${s.role})`, '')
    lines.push(s.text, '')
    lines.push(`*On screen:* ${s.action}`)
    if (s.route) lines.push(`*Route:* \`${s.route}\``)
    if (s.gap) lines.push(`*Gap:* ${s.gap}`)
    if (s.producerNote) lines.push(`*Not spoken:* ${s.producerNote}`)
    lines.push('')
  }
  lines.push(`---\nEstimated speech: ${total.toFixed(1)}s at ${n.wpm} wpm`)
  return lines.join('\n') + '\n'
}

/**
 * The transcript.py layout (title, one block per narration step) with a run
 * clock, trail intent, step status, and visual critique verdicts.
 */
export function renderTranscript(n: Narration, recipe: Recipe, trace: TraceStep[], critique: Record<string, CritiqueVerdict>): string {
  const byId = new Map(trace.map((t) => [t.id, t]))
  const intents = new Map(recipe.steps.map((s) => [s.id, s.intent]))
  const lines = [`# ${n.title}`, '']
  if (n.audience) lines.push(`_Audience: ${n.audience}_`, '')
  if (n.producerNote) lines.push(`> Producer: ${n.producerNote}`, '')
  let t = 0
  let speech = 0
  for (const s of n.steps) {
    speech += s.seconds
    const start = t
    const run = byId.get(s.id)
    t += run ? run.ms / 1000 : s.seconds
    lines.push(`## [${clock(start)} - ${clock(t)}] ${s.id}  (${s.role})`, '')
    lines.push(s.text, '')
    lines.push(`*On screen:* ${s.action}`)
    if (s.route) lines.push(`*Route:* \`${s.route}\``)
    if (s.gap) lines.push(`*Gap:* ${s.gap}`)
    if (s.producerNote) lines.push(`*Not spoken:* ${s.producerNote}`)
    const intent = intents.get(s.id)
    if (intent) lines.push(`*Trail:* ${intent}`)
    if (run) lines.push(`*Run:* ${run.status}${run.reason ? ` (${run.reason})` : ''}`)
    for (const [key, v] of Object.entries(critique)) {
      if (key.startsWith(`${s.id}/`)) lines.push(`*Visual:* ${key.slice(s.id.length + 1)} ${v.kind}${v.kind === 'block' || v.kind === 'unavailable' ? ` (${v.reason})` : ''}`)
    }
    lines.push('')
  }
  lines.push(`---\nEstimated speech: ${speech.toFixed(1)}s at ${n.wpm} wpm. Recorded span: ${clock(t)}.`)
  return lines.join('\n') + '\n'
}

export function writeDocsTranscript(guide: string, narration: Narration, rootDir = ROOT): string {
  const outDir = join(rootDir, 'docs/guides/narration/transcripts')
  mkdirSync(outDir, { recursive: true })
  const dest = join(outDir, `${guide}.md`)
  writeFileSync(dest, renderDocsTranscript(narration))
  return dest
}

// ------------------------------------------------------------------ run

interface TraceRecord { id: string; ok: boolean; skipped: boolean; ms: number; reason?: string; error?: string }

function arg(name: string, fallback?: string): string | undefined {
  const eq = process.argv.find((a) => a.startsWith(`--${name}=`))
  if (eq) return eq.slice(name.length + 3)
  const ix = process.argv.indexOf(`--${name}`)
  if (ix === -1) return fallback
  const next = process.argv[ix + 1]
  return next && !next.startsWith('--') ? next : 'true'
}

function argsList(name: string): string[] {
  const out: string[] = []
  for (let i = 0; i < process.argv.length; i++) {
    const a = process.argv[i] ?? ''
    if (a.startsWith(`--${name}=`)) {
      out.push(...a.slice(name.length + 3).split(',').map((s) => s.trim()).filter(Boolean))
    } else if (a === `--${name}`) {
      const next = process.argv[i + 1]
      if (next && !next.startsWith('--')) {
        out.push(...next.split(',').map((s) => s.trim()).filter(Boolean))
        i += 1
      }
    }
  }
  return out
}

async function httpOk(url: string): Promise<boolean> {
  try { return (await fetch(url, { signal: AbortSignal.timeout(2000) })).ok } catch { return false }
}

export async function capabilities(backend: string, env: Record<string, string | undefined> = process.env): Promise<Set<string>> {
  const caps = new Set<string>()
  if (await httpOk(`${backend}/sezs/session/health`)) caps.add('server')
  if (env.SEZS_SPLASH === '1' || env.NEXT_PUBLIC_SEZS_SPLASH === '1') caps.add('splash')
  if (env.SEZS_TRAIL_COOKIE) caps.add('usher')
  if (env.SEZS_TRAIL_EMAIL && (await httpOk(`${backend}/sezs/auth/email/health`))) caps.add('email')
  if (env.SEZS_TRAIL_EMAIL_CODE) caps.add('email-code')
  const runtimeUrl = (env.SEZS_EVENT_RUNTIME ?? 'http://127.0.0.1:3062').replace(/\/$/, '')
  if (await httpOk(`${runtimeUrl}/v1/bitchat/sim/status`)) caps.add('bitchat_ble_sim')
  for (const [name, cap] of [
    ['SEZS_TRAIL_TICKET_URI', 'ticket-uri'],
    ['SEZS_TRAIL_REGISTER_KEY', 'register-key'],
    ['SEZS_TRAIL_PAYOUT_ZEC', 'payout-addresses'],
    ['SEZS_TRAIL_ZAFU', 'zafu'],
  ] as const) {
    if (env[name]) caps.add(cap)
  }
  return caps
}

/**
 * Same slot fill as trail-capture.py, but text-level: copy each ran step's still
 * into its narration slot and flip that slot's `status:` to captured, leaving
 * every other byte of the narration YAML as committed.
 */
export function fillSlots(guide: string, shots: string, rootDir = ROOT): number {
  const narrationPath = join(rootDir, 'docs/guides/narration', `${guide}.yaml`)
  if (!existsSync(narrationPath)) return 0
  const narration = loadYaml(readFileSync(narrationPath, 'utf8'))
  if (!isObj(narration) || !Array.isArray(narration.steps)) return 0
  let text = readFileSync(narrationPath, 'utf8')
  let copied = 0
  for (const step of narration.steps) {
    if (!isObj(step) || typeof step.id !== 'string' || !Array.isArray(step.video_slots)) continue
    for (const slot of step.video_slots) {
      if (!isObj(slot) || slot.type !== 'still-screenshot' || slot.source_app !== 'sezs-web' || typeof slot.path !== 'string') continue
      const device = slot.source_device === 'web-desktop-1440' ? 'desktop' : slot.source_device === 'web-mobile-390' ? 'mobile' : null
      const src = join(shots, `${step.id}-${device}.png`)
      if (!device || !existsSync(src)) continue
      const dest = join(rootDir, slot.path)
      mkdirSync(resolve(dest, '..'), { recursive: true })
      copyFileSync(src, dest)
      copied += 1
      const pathIdx = text.indexOf(`path: ${slot.path}\n`)
      if (pathIdx === -1) continue
      const nextStep = text.indexOf('\n- id:', pathIdx)
      const nextSlot = text.indexOf('\n  - ', pathIdx)
      const end = [nextStep, nextSlot].filter((n) => n !== -1).sort((a, b) => a - b)[0] ?? text.length
      const slice = text.slice(pathIdx, end)
      const replaced = slice.replace(/status:\s*(?:placeholder|planned|missing)/, 'status: captured')
      if (replaced !== slice) text = text.slice(0, pathIdx) + replaced + text.slice(end)
    }
  }
  if (copied) writeFileSync(narrationPath, text)
  return copied
}

async function main(): Promise<number> {
  const guide = arg('guide')
  if (!guide) {
    console.error('usage: trailblaze-qa.ts --guide <id> [--video] [--critique on|off] [--viewport desktop|mobile|both] [--staff] [--prompt-dir <dir>] [--prompt-overlay <name>] [--write-docs-transcript|--no-docs-transcript] [--dry-run] [--no-slots]')
    return 2
  }
  const recipePath = join(ROOT, 'trails/guides', guide, 'recipe.trail.yaml')
  if (!existsSync(recipePath)) { console.error(`trailblaze-qa: no recipe at trails/guides/${guide}/recipe.trail.yaml`); return 2 }
  let recipe: Recipe
  try { recipe = parseRecipe(loadYaml(readFileSync(recipePath, 'utf8'))) } catch (e) {
    console.error(`trailblaze-qa: ${e instanceof Error ? e.message : String(e)}`); return 2
  }
  if (recipe.guide !== guide) { console.error(`trailblaze-qa: recipe names guide ${recipe.guide}`); return 2 }
  const promptDir = resolve(arg('prompt-dir') ?? DEFAULT_PROMPT_DIR)
  const extraOverlays = argsList('prompt-overlay')
  const checkpoints = recipe.steps.filter((s) => s.critique !== null)

  // Validate base rubric and overlays up front so bad prompt names fail fast.
  try {
    for (const s of checkpoints) {
      for (const v of recipe.viewports) {
        loadCritiquePrompt({ promptDir, viewport: v, focusTags: s.focus, extraOverlays })
      }
    }
    if (checkpoints.length === 0) loadCritiquePrompt({ promptDir, extraOverlays })
  } catch (e) {
    console.error(`trailblaze-qa: ${e instanceof Error ? e.message : String(e)}`); return 2
  }

  if (arg('dry-run')) {
    console.log(`recipe ${recipe.guide}: ${recipe.steps.length} steps, ${checkpoints.length} critique checkpoints, viewports=${recipe.viewports.join(',')}`)
    for (const s of recipe.steps) {
      console.log(`  ${s.id} requires=${s.requires.join(',') || '-'} critique=${s.critique ?? '-'} focus=${s.focus.join(',') || '-'}`)
    }
    return 0
  }

  const app = (arg('app') ?? process.env.SEZS_APP ?? 'http://127.0.0.1:3051').replace(/\/$/, '')
  const backend = (arg('backend') ?? process.env.SEZS_BACKEND ?? 'http://127.0.0.1:3058').replace(/\/$/, '')
  const viewport = arg('viewport', 'both')!
  if (!['desktop', 'mobile', 'both'].includes(viewport)) { console.error(`trailblaze-qa: bad viewport ${viewport}`); return 2 }
  const critiqueOn = arg('critique', 'on') !== 'off'
  const outDir = join(ROOT, 'e2e-artifacts/trails')
  mkdirSync(outDir, { recursive: true })
  const tmp = mkdtempSync(join(tmpdir(), `sezs-tb-${guide}-`))

  try {
    const caps = await capabilities(backend)
    const env: NodeJS.ProcessEnv = { ...process.env, SEZS_TRAIL_REGISTER_NAME: process.env.SEZS_TRAIL_REGISTER_NAME ?? 'Artist vendor' }
    if (arg('staff')) {
      const login = spawnSync('node', [join(ROOT, 'scripts/guides/staff-session.mjs'), app, arg('staff-key', 'usher')!], { env, encoding: 'utf8' })
      try {
        const parsed = JSON.parse(login.stdout.trim().split('\n').at(-1) ?? '') as { header: string; role: string; address: string }
        caps.add('usher'); caps.add('staff'); env.SEZS_TRAIL_COOKIE = parsed.header
      } catch { console.error(`trailblaze-qa: staff login failed: ${login.stderr.trim().slice(0, 200)}`) }
    }
    console.log(`trailblaze-qa: capabilities ${[...caps].sort().join(', ') || 'none'}`)

    // Hands: lower the recipe and replay it with the existing CDP runner.
    const trailJson = join(tmp, 'trail.json')
    writeFileSync(trailJson, JSON.stringify(toGuideTrail(recipe)))
    const shots = join(tmp, 'shots')
    const tracePath = join(outDir, `${guide}-${viewport}.json`)
    const video = arg('video') ? join(ROOT, 'docs/guides/video', `${guide}-trail.mp4`) : null
    if (video) mkdirSync(join(ROOT, 'docs/guides/video'), { recursive: true })
    const run = spawnSync('node', [
      RUNNER, `--trail=${trailJson}`, `--app=${app}`, `--backend=${backend}`, `--viewport=${viewport}`,
      `--shots=${shots}`, `--trace=${tracePath}`, ...(video ? [`--video=${video}`] : []),
    ], { env: { ...env, SEZS_TRAIL_CAPS: [...caps].join(',') }, encoding: 'utf8', stdio: ['ignore', 'inherit', 'inherit'] })
    const traceDoc = existsSync(tracePath) ? JSON.parse(readFileSync(tracePath, 'utf8')) as { steps: TraceRecord[] } : { steps: [] }
    const trace: TraceStep[] = traceDoc.steps.map((s) => ({
      id: s.id, status: s.ok ? 'ok' : s.skipped ? 'skip' : 'fail', ms: s.ms,
      ...(s.reason ?? s.error ? { reason: s.reason ?? s.error } : {}),
    }))
    const functionalOk = run.status === 0 && trace.length > 0 && trace.every((s) => s.status !== 'fail')

    // Docs: fill narration still slots the same way trail-capture.py does.
    const noSlots = Boolean(arg('no-slots'))
    if (!noSlots && existsSync(shots)) console.log(`trailblaze-qa: filled ${fillSlots(guide, shots)} still slot(s)`)

    // Eyes: critique each checkpoint still, per viewport, recording prompt hash + overlays.
    const critique: Record<string, CritiqueVerdict> = {}
    const promptsUsed: Record<string, { hash: string; overlays: string[] }> = {}
    if (critiqueOn) {
      const ep = visionEndpoint(process.env)
      const views = viewport === 'both' ? recipe.viewports : VIEWPORTS.filter((v) => v === viewport)
      for (const s of checkpoints) {
        for (const v of views) {
          const shot = join(shots, `${s.id}-${v}.png`)
          if (!existsSync(shot)) continue
          const key = `${s.id}/${s.critique}@${v}`
          const bundle = loadCritiquePrompt({ promptDir, viewport: v, focusTags: s.focus, extraOverlays })
          promptsUsed[key] = { hash: bundle.hash, overlays: bundle.overlays }
          critique[key] = await critiqueImage(ep, readFileSync(shot), key, 60_000, bundle)
          console.log(`trailblaze-qa: critique ${key} -> ${critique[key]!.kind} (prompt=${bundle.hash} overlays=${bundle.overlays.join(',') || 'base'})`)
        }
      }
    }
    const promptDirRel = relative(ROOT, promptDir) || '.'
    writeFileSync(
      join(outDir, `${guide}-critique.json`),
      JSON.stringify({ guide, model: visionEndpoint(process.env).model, promptDir: promptDirRel, prompts: promptsUsed, critique }, null, 2) + '\n',
    )

    // Docs: write timestamped QA transcript + docs-parity transcript (docs/guides/narration/transcripts/<guide>.md).
    const narrationPath = join(ROOT, 'docs/guides/narration', `${guide}.yaml`)
    let transcript: string | null = null
    let docsTranscript: string | null = null
    if (existsSync(narrationPath)) {
      const narration = parseNarration(loadYaml(readFileSync(narrationPath, 'utf8')))
      transcript = renderTranscript(narration, recipe, trace, critique)
      const dest = join(outDir, `${guide}-transcript.md`)
      writeFileSync(dest, transcript)
      console.log(`trailblaze-qa: transcript ${dest.slice(ROOT.length + 1)}`)
      const shouldWriteDocs = arg('write-docs-transcript') ? true : (!noSlots && !arg('no-docs-transcript'))
      if (shouldWriteDocs) {
        const docsDest = writeDocsTranscript(guide, narration)
        docsTranscript = docsDest.slice(ROOT.length + 1)
        console.log(`trailblaze-qa: docs transcript ${docsTranscript}`)
      }
    }

    const blocked = Object.values(critique).filter(verdictFails).length
    const warned = Object.values(critique).filter((v) => v.kind === 'warn').length
    const summary = {
      guide,
      functional: functionalOk ? 'pass' : 'fail',
      steps: { ok: trace.filter((s) => s.status === 'ok').length, skipped: trace.filter((s) => s.status === 'skip').length, failed: trace.filter((s) => s.status === 'fail').length },
      critique: critiqueOn ? { checkpoints: Object.keys(critique).length, blocked, warned, promptDir: promptDirRel, prompts: promptsUsed } : 'off',
      video: video && existsSync(video) ? video.slice(ROOT.length + 1) : null,
      transcript: transcript ? `e2e-artifacts/trails/${guide}-transcript.md` : null,
      docsTranscript,
      gate: functionalOk && blocked === 0 ? 'pass' : 'fail',
    }
    writeFileSync(join(outDir, `${guide}-qa.json`), JSON.stringify(summary, null, 2) + '\n')
    console.log(`trailblaze-qa: functional ${summary.functional}, critique blocked ${blocked}, gate ${summary.gate}`)
    return summary.gate === 'pass' ? 0 : 1
  } finally {
    rmSync(tmp, { recursive: true, force: true })
  }
}

if (META.main) {
  main().then((code) => { process.exitCode = code }, (e: unknown) => {
    console.error(`trailblaze-qa: ${e instanceof Error ? e.message : String(e)}`)
    process.exitCode = 1
  })
}
