#!/usr/bin/env -S node --disable-warning=MODULE_TYPELESS_PACKAGE_JSON
/**
 * One Trailblaze recipe -> three outputs: functional replay, visual-model
 * critique, recorded walkthrough + timestamped guide transcript.
 *
 *   bun scripts/guides/trailblaze-qa.ts --guide registration-and-purchase [--video]
 *       [--critique on|off] [--viewport desktop|mobile|both] [--staff]
 *   bun scripts/guides/trailblaze-qa.ts --guide email-sign-in --dry-run
 *
 * Input:  trails/guides/<guide>/recipe.trail.yaml  (unified Trailblaze trail;
 *         SEZs annotations under config.metadata.sezs, positional per step)
 * Hands:  the recipe is lowered to the guide-trail shape and replayed by the
 *         existing CDP runner, scripts/guides/trail-run.mjs (no JVM needed).
 * Eyes:   each checkpoint still is sent to an OpenAI-compatible vision model
 *         (VLM_BASE_URL, default loopback llama-swap) and judged on a fixed
 *         rubric. Unreachable model or unparseable answer fails closed.
 * Docs:   stills land in docs/guides/shots/<guide>/ and the narration slots are
 *         marked captured exactly as trail-capture.py does; the raw video is
 *         docs/guides/video/<guide>-trail.mp4; the transcript is written in the
 *         transcript.py layout with run timestamps.
 *
 * Exit: 0 pass, 1 functional failure or critique blocker, 2 bad recipe/usage.
 */
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const ROOT = resolve(import.meta.dirname, '../..')
const RUNNER = join(ROOT, 'scripts/guides/trail-run.mjs')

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

const css = (ref: Json | undefined, at: string): string => {
  const r = str(ref, at)
  if (!r.startsWith('css=')) throw new RecipeError(`${at}: SEZs recipes bind stable selectors; use css=<selector>, got ${r}`)
  return r.slice(4)
}

/** One recorded Trailblaze web tool -> one guide-trail action. */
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

const csv = (v: Json | undefined): string[] =>
  typeof v === 'string' ? v.split(',').map((s) => s.trim()).filter(Boolean) : []

export function parseRecipe(doc: Json): Recipe {
  const root = obj(doc, 'recipe')
  keysOnly(root, ['config', 'trailhead', 'trail'], 'recipe')
  if (root.trailhead !== undefined) throw new RecipeError('recipe.trailhead: not supported; put the bootstrap in the first step')
  const config = obj(root.config, 'config')
  const meta = obj(obj(config.metadata, 'config.metadata').sezs, 'config.metadata.sezs')
  keysOnly(meta, ['guide', 'viewports', 'steps'], 'config.metadata.sezs')
  const guide = str(meta.guide, 'config.metadata.sezs.guide')
  const title = typeof config.description === 'string' ? config.description : guide
  const viewports = meta.viewports === undefined ? [...VIEWPORTS] : csv(meta.viewports).map((v) => {
    if (v !== 'desktop' && v !== 'mobile') throw new RecipeError(`config.metadata.sezs.viewports: unknown viewport ${v}`)
    return v
  })
  const notes = list(meta.steps, 'config.metadata.sezs.steps')
  const trail = list(root.trail, 'trail')
  if (notes.length !== trail.length) {
    throw new RecipeError(`config.metadata.sezs.steps has ${notes.length} entries but trail has ${trail.length}; annotations are positional`)
  }
  const seen = new Set<string>()
  const steps = trail.map((raw, i): RecipeStep => {
    const at = `trail[${i}]`
    const s = obj(raw, at)
    keysOnly(s, ['step', 'verify', 'recording'], at)
    if ((s.step === undefined) === (s.verify === undefined)) throw new RecipeError(`${at}: exactly one of step/verify`)
    const intent = str(s.step ?? s.verify, `${at}.step`)
    const note = obj(notes[i], `config.metadata.sezs.steps[${i}]`)
    keysOnly(note, ['id', 'requires', 'critique'], `config.metadata.sezs.steps[${i}]`)
    const id = str(note.id, `config.metadata.sezs.steps[${i}].id`)
    if (seen.has(id)) throw new RecipeError(`duplicate step id ${id}`)
    seen.add(id)
    const rec = s.recording === undefined ? {} : obj(s.recording, `${at}.recording`)
    keysOnly(rec, ['web'], `${at}.recording`)
    const tools = rec.web === undefined ? [] : list(rec.web, `${at}.recording.web`)
    return {
      id, intent,
      requires: csv(note.requires),
      critique: note.critique === undefined ? null : str(note.critique, `config.metadata.sezs.steps[${i}].critique`),
      actions: tools.map((t, j) => lowerTool(t, `${at}.recording.web[${j}]`)),
    }
  })
  return { guide, title, viewports, steps }
}

/** The guide-trail document trail-run.mjs (and trail-capture.py) already read. */
export function toGuideTrail(r: Recipe): Obj {
  return {
    guide: r.guide,
    title: r.title,
    base_url: 'http://127.0.0.1:3051',
    steps: r.steps.map((s) => ({
      id: s.id,
      ...(s.requires.length ? { requires: s.requires } : {}),
      actions: s.actions as unknown as Json,
    })),
  }
}

// ------------------------------------------------------------------ critique

export const CHECKS = ['clipping', 'overlap', 'contrast', 'overflow', 'parity'] as const
export type Check = typeof CHECKS[number]
type Severity = 'minor' | 'major' | 'blocker'

export interface Finding { check: Check; severity: Severity; note: string }

export type CritiqueVerdict =
  | { kind: 'pass'; findings: Finding[] }
  | { kind: 'warn'; findings: Finding[] }
  | { kind: 'block'; findings: Finding[]; reason: string }
  | { kind: 'unavailable'; reason: string }

const isCheck = (v: unknown): v is Check => typeof v === 'string' && (CHECKS as readonly string[]).includes(v)
const isSeverity = (v: unknown): v is Severity => v === 'minor' || v === 'major' || v === 'blocker'

/**
 * Parse-don't-validate: the model's JSON becomes a verdict or `unavailable`.
 * A model-declared pass is downgraded by its own findings: any blocker blocks,
 * any major warns.
 */
export function parseVerdict(text: string): CritiqueVerdict {
  const start = text.indexOf('{')
  const end = text.lastIndexOf('}')
  if (start === -1 || end <= start) return { kind: 'unavailable', reason: 'no JSON object in model answer' }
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

export const RUBRIC_PROMPT = [
  'You are reviewing one screenshot of a web app for visual defects.',
  'Judge exactly these checks: clipping (text or controls cut off), overlap (elements covering each other),',
  'contrast (text hard to read against its background), overflow (content wider than the viewport or unwanted',
  'horizontal scroll), parity (components that should match look inconsistent: buttons, cards, spacing, fonts).',
  'Answer with one JSON object and nothing else:',
  '{"verdict":"pass|warn|block","findings":[{"check":"clipping|overlap|contrast|overflow|parity","severity":"minor|major|blocker","note":"..."}]}',
  'Use block only when a defect stops someone from reading or using the screen.',
].join(' ')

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

export async function critiqueImage(ep: VisionEndpoint, png: Buffer, checkpoint: string, timeoutMs = 60_000): Promise<CritiqueVerdict> {
  if (!ep.allowNonLoopback && !isLoopback(ep.baseUrl)) {
    return { kind: 'unavailable', reason: `${ep.baseUrl} is not loopback (set VLM_ALLOW_NON_LOOPBACK=1 to permit)` }
  }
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
            { type: 'text', text: `${RUBRIC_PROMPT}\nCheckpoint: ${checkpoint}` },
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

export interface NarrationStep { id: string; role: string; text: string; action: string; route: string | null; seconds: number }
export interface Narration { title: string; audience: string | null; wpm: number; steps: NarrationStep[] }

export function parseNarration(doc: Json): Narration {
  const d = obj(doc, 'narration')
  const timing = isObj(d.timing) ? d.timing : {}
  return {
    title: str(d.title, 'narration.title'),
    audience: typeof d.audience === 'string' ? d.audience : null,
    wpm: typeof timing.words_per_minute === 'number' ? timing.words_per_minute : 140,
    steps: list(d.steps, 'narration.steps').map((s, i) => {
      const o = obj(s, `narration.steps[${i}]`)
      const ui = isObj(o.expected_ui) ? o.expected_ui : {}
      return {
        id: str(o.id, `narration.steps[${i}].id`),
        role: typeof o.role === 'string' ? o.role : 'step',
        text: typeof o.narration_ste === 'string' ? o.narration_ste.split(/\s+/).filter(Boolean).join(' ') : '',
        action: typeof o.on_screen_action === 'string' ? o.on_screen_action : '',
        route: typeof ui.route === 'string' ? ui.route : null,
        seconds: Number(o.estimated_speech_seconds ?? 0) || 0,
      }
    }),
  }
}

export type StepStatus = 'ok' | 'skip' | 'fail'
export interface TraceStep { id: string; status: StepStatus; ms: number; reason?: string }

const clock = (s: number): string => `${String(Math.floor(s / 60)).padStart(2, '0')}:${(s % 60).toFixed(1).padStart(4, '0')}`

/**
 * The transcript.py layout (title, one block per narration step) with a run
 * clock. Trail steps advance the clock by their measured time; intro, outro
 * and steps the trail does not drive advance it by estimated speech.
 */
export function renderTranscript(n: Narration, recipe: Recipe, trace: TraceStep[], critique: Record<string, CritiqueVerdict>): string {
  const byId = new Map(trace.map((t) => [t.id, t]))
  const intents = new Map(recipe.steps.map((s) => [s.id, s.intent]))
  const lines = [`# ${n.title}`, '']
  if (n.audience) lines.push(`_Audience: ${n.audience}_`, '')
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

async function httpOk(url: string): Promise<boolean> {
  try { return (await fetch(url, { signal: AbortSignal.timeout(2000) })).ok } catch { return false }
}

async function capabilities(backend: string): Promise<Set<string>> {
  const caps = new Set<string>()
  if (await httpOk(`${backend}/sezs/session/health`)) caps.add('server')
  if (process.env.SEZS_SPLASH === '1' || process.env.NEXT_PUBLIC_SEZS_SPLASH === '1') caps.add('splash')
  if (process.env.SEZS_TRAIL_COOKIE) caps.add('usher')
  if (process.env.SEZS_TRAIL_EMAIL && (await httpOk(`${backend}/sezs/auth/email/health`))) caps.add('email')
  if (process.env.SEZS_TRAIL_EMAIL_CODE) caps.add('email-code')
  for (const [name, cap] of [['SEZS_TRAIL_REGISTER_KEY', 'register-key'], ['SEZS_TRAIL_PAYOUT_ZEC', 'payout-addresses'], ['SEZS_TRAIL_ZAFU', 'zafu']] as const) {
    if (process.env[name]) caps.add(cap)
  }
  return caps
}

/**
 * Same slot fill as trail-capture.py, but text-level: copy each ran step's still
 * into its narration slot and flip that slot's `status:` to captured, leaving
 * every other byte of the narration YAML as committed.
 */
function fillSlots(guide: string, shots: string): number {
  const narrationPath = join(ROOT, 'docs/guides/narration', `${guide}.yaml`)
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
      const dest = join(ROOT, slot.path)
      mkdirSync(resolve(dest, '..'), { recursive: true })
      copyFileSync(src, dest)
      copied += 1
      const at = text.indexOf(`path: ${slot.path}\n`)
      if (at === -1) continue
      const statusAt = text.indexOf('status: placeholder', at)
      const nextSlot = text.indexOf('\n  - id:', at)
      if (statusAt !== -1 && (nextSlot === -1 || statusAt < nextSlot)) {
        text = text.slice(0, statusAt) + 'status: captured' + text.slice(statusAt + 'status: placeholder'.length)
      }
    }
  }
  if (copied) writeFileSync(narrationPath, text)
  return copied
}

async function main(): Promise<number> {
  const guide = arg('guide')
  if (!guide) {
    console.error('usage: trailblaze-qa.ts --guide <id> [--video] [--critique on|off] [--viewport desktop|mobile|both] [--staff] [--dry-run] [--no-slots]')
    return 2
  }
  const recipePath = join(ROOT, 'trails/guides', guide, 'recipe.trail.yaml')
  if (!existsSync(recipePath)) { console.error(`trailblaze-qa: no recipe at trails/guides/${guide}/recipe.trail.yaml`); return 2 }
  let recipe: Recipe
  try { recipe = parseRecipe(loadYaml(readFileSync(recipePath, 'utf8'))) } catch (e) {
    console.error(`trailblaze-qa: ${e instanceof Error ? e.message : String(e)}`); return 2
  }
  if (recipe.guide !== guide) { console.error(`trailblaze-qa: recipe names guide ${recipe.guide}`); return 2 }
  const checkpoints = recipe.steps.filter((s) => s.critique !== null)
  if (arg('dry-run')) {
    for (const s of recipe.steps) console.log(`  ${guide}/${s.id} actions=${s.actions.length} requires=${s.requires.join(',') || '-'} critique=${s.critique ?? '-'}`)
    console.log(`trailblaze-qa: ${recipe.steps.length} steps, ${checkpoints.length} critique checkpoints, viewports ${recipe.viewports.join(',')}`)
    return 0
  }

  const app = (arg('app', process.env.SEZS_APP ?? 'http://127.0.0.1:3051') ?? '').replace(/\/$/, '')
  const backend = (arg('backend', process.env.SEZS_BACKEND ?? 'http://127.0.0.1:3058') ?? '').replace(/\/$/, '')
  const viewport = arg('viewport', 'both') ?? 'both'
  const critiqueOn = (arg('critique', 'on') ?? 'on') !== 'off'
  const outDir = join(ROOT, 'e2e-artifacts/trails')
  mkdirSync(outDir, { recursive: true })
  const tmp = mkdtempSync(join(tmpdir(), `sezs-qa-${guide}-`))
  try {
    const caps = await capabilities(backend)
    const env: Record<string, string | undefined> = { ...process.env }
    if (arg('staff')) {
      const login = spawnSync('node', [join(ROOT, 'scripts/guides/staff-session.mjs'), app, arg('staff-key', 'usher') ?? 'usher'], { env, encoding: 'utf8' })
      const line = login.stdout.trim().split('\n').pop() ?? ''
      try {
        const s = JSON.parse(line) as { header: string; role: string }
        env.SEZS_TRAIL_COOKIE = s.header
        env.SEZS_TRAIL_SESSION = JSON.stringify({ credId: `lab-${s.role}`, authenticators: [{ credId: `lab-${s.role}`, label: 'lab', addedAt: 0 }] })
        caps.add('usher')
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
    if (!arg('no-slots') && existsSync(shots)) console.log(`trailblaze-qa: filled ${fillSlots(guide, shots)} still slot(s)`)

    // Eyes: critique each checkpoint still, per viewport.
    const critique: Record<string, CritiqueVerdict> = {}
    if (critiqueOn) {
      const ep = visionEndpoint(process.env)
      const views = viewport === 'both' ? recipe.viewports : VIEWPORTS.filter((v) => v === viewport)
      for (const s of checkpoints) {
        const status = trace.find((t) => t.id === s.id)?.status
        for (const v of views) {
          const key = `${s.id}/${s.critique}@${v}`
          const png = join(shots, `${s.id}-${v}.png`)
          if (status === 'skip') {
            // An honest capability skip is reported, not judged, and does not block.
            critique[key] = { kind: 'warn', findings: [{ check: 'parity', severity: 'minor', note: 'step skipped: capability absent' }] }
            continue
          }
          if (status !== 'ok' || !existsSync(png)) {
            critique[key] = { kind: 'unavailable', reason: `no still (${status ?? 'not run'})` }
            continue
          }
          critique[key] = await critiqueImage(ep, readFileSync(png), `${guide} ${key}`)
        }
      }
    }
    for (const [k, v] of Object.entries(critique)) console.log(`${v.kind.padEnd(11)} ${k}${'reason' in v ? ` (${v.reason})` : ''}`)
    writeFileSync(join(outDir, `${guide}-critique.json`), JSON.stringify({ guide, model: visionEndpoint(process.env).model, critique }, null, 2) + '\n')

    // Docs: timestamped transcript in the transcript.py layout.
    const narrationPath = join(ROOT, 'docs/guides/narration', `${guide}.yaml`)
    let transcript: string | null = null
    if (existsSync(narrationPath)) {
      transcript = renderTranscript(parseNarration(loadYaml(readFileSync(narrationPath, 'utf8'))), recipe, trace, critique)
      const dest = join(outDir, `${guide}-transcript.md`)
      writeFileSync(dest, transcript)
      console.log(`trailblaze-qa: transcript ${dest.slice(ROOT.length + 1)}`)
    }

    const blocked = Object.values(critique).filter(verdictFails).length
    const warned = Object.values(critique).filter((v) => v.kind === 'warn').length
    const summary = {
      guide, functional: functionalOk ? 'pass' : 'fail',
      steps: { ok: trace.filter((s) => s.status === 'ok').length, skipped: trace.filter((s) => s.status === 'skip').length, failed: trace.filter((s) => s.status === 'fail').length },
      critique: critiqueOn ? { checkpoints: Object.keys(critique).length, blocked, warned } : 'off',
      video: video && existsSync(video) ? video.slice(ROOT.length + 1) : null,
      transcript: transcript ? `e2e-artifacts/trails/${guide}-transcript.md` : null,
      gate: functionalOk && blocked === 0 ? 'pass' : 'fail',
    }
    writeFileSync(join(outDir, `${guide}-qa.json`), JSON.stringify(summary, null, 2) + '\n')
    console.log(`trailblaze-qa: functional ${summary.functional}, critique blocked ${blocked}, gate ${summary.gate}`)
    return summary.gate === 'pass' ? 0 : 1
  } finally {
    rmSync(tmp, { recursive: true, force: true })
  }
}

if (import.meta.main) {
  main().then((code) => { process.exitCode = code }, (e: unknown) => {
    console.error(`trailblaze-qa: ${e instanceof Error ? e.message : String(e)}`)
    process.exitCode = 1
  })
}
