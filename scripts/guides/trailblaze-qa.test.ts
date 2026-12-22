import { describe, expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import {
  critiqueImage, loadYaml, parseNarration, parseRecipe, parseVerdict, RecipeError,
  renderTranscript, toGuideTrail, verdictFails, visionEndpoint, type TraceStep,
} from './trailblaze-qa.ts'

const ROOT = resolve(import.meta.dirname, '../..')
const recipeText = (guide: string) => readFileSync(resolve(ROOT, 'trails/guides', guide, 'recipe.trail.yaml'), 'utf8')

type GuideTrail = { steps: { id: string; requires?: string[]; expect?: string; actions: Record<string, unknown>[] }[] }

describe('recipe parsing', () => {
  test('purchase recipe lowers Trailblaze web tools to guide-trail actions', () => {
    const r = parseRecipe(loadYaml(recipeText('registration-and-purchase')))
    expect(r.guide).toBe('registration-and-purchase')
    expect(r.steps.map((s) => s.id)).toEqual([
      'purchase-02', 'purchase-03', 'purchase-04', 'purchase-05', 'purchase-06',
      'purchase-07', 'purchase-08', 'purchase-09', 'purchase-10',
    ])
    expect(r.steps[0]?.actions).toEqual([
      { goto: '/tickets' },
      { waitFor: "[data-sezs='tickets-rail-zec']" },
      { waitText: 'Choose a payment method' },
    ])
    expect(r.steps[1]?.actions[2]).toEqual({ fill: { selector: '#ticket-qty', value: '1' } })
    expect(r.steps[5]?.actions[0]).toEqual({ pay: { rail: 'zec' } })
    expect(r.steps[5]?.requires).toEqual(['splash'])
    expect(r.steps.filter((s) => s.critique).map((s) => s.critique))
      .toEqual(['tickets', 'checkout-modal', 'invoice', 'paid', 'ticket-card', 'register'])
  })

  test('email sign-in recipe parses and keeps env placeholders for the runner', () => {
    const r = parseRecipe(loadYaml(recipeText('email-sign-in')))
    expect(r.steps.map((s) => s.id)).toEqual(['email-02', 'email-03', 'email-04', 'email-05'])
    expect(r.steps[2]?.actions[0]).toEqual({
      fill: { selector: "[data-sezs='email-signin-email']", value: '{{env.SEZS_TRAIL_EMAIL}}' },
    })
  })

  test('lowered recipe performs the same actions as the committed guide trail', () => {
    for (const guide of ['registration-and-purchase', 'email-sign-in']) {
      const lowered = toGuideTrail(parseRecipe(loadYaml(recipeText(guide)))) as unknown as GuideTrail
      const committed = loadYaml(readFileSync(resolve(ROOT, 'trails/guides', guide, 'trail.yaml'), 'utf8')) as GuideTrail
      expect(lowered.steps.map((s) => s.id)).toEqual(committed.steps.map((s) => s.id))
      committed.steps.forEach((c, i) => {
        const l = lowered.steps[i]
        expect(l?.requires ?? []).toEqual(c.requires ?? [])
        // "expect: text" in the guide trail is the same check as waitText.
        const want = [...c.actions, ...(c.expect ? [{ waitText: c.expect }] : [])]
          .filter((a) => !('waitMs' in a) && !('scroll' in a))
        const got = (l?.actions ?? []).map((a) => JSON.stringify(a))
        for (const e of want) expect(got).toContain(JSON.stringify(e))
      })
    }
  })

  test('rejects annotations that do not line up with trail steps', () => {
    const doc = loadYaml(recipeText('email-sign-in')) as { config: { metadata: { sezs: { steps: unknown[] } } } }
    doc.config.metadata.sezs.steps.pop()
    expect(() => parseRecipe(doc as never)).toThrow(/positional/)
  })

  test('rejects step-level keys outside the Trailblaze schema, unknown tools, non-css refs', () => {
    const bad = loadYaml(recipeText('email-sign-in')) as { trail: Record<string, unknown>[] }
    const first = bad.trail[0]
    if (first) first.critique = 'keys'
    expect(() => parseRecipe(bad as never)).toThrow(/unknown key/)
    const head = 'config:\n  metadata:\n    sezs:\n      guide: g\n      steps: [{id: a}]\ntrail:\n  - step: x\n    recording:\n      web:\n'
    expect(() => parseRecipe(loadYaml(head + '        - web_teleport: {ref: "css=a"}\n'))).toThrow(/unsupported tool/)
    expect(() => parseRecipe(loadYaml(head + '        - web_click: {ref: e5}\n'))).toThrow(/css=/)
    expect(() => parseRecipe(loadYaml(head + '        - web_click: {ref: "css=a"}\n'))).not.toThrow()
    expect(RecipeError.prototype).toBeInstanceOf(Error)
  })
})

describe('critique verdicts', () => {
  test('pass, warn, block parse into the union', () => {
    expect(parseVerdict('{"verdict":"pass","findings":[]}')).toEqual({ kind: 'pass', findings: [] })
    const warn = parseVerdict('~~~json\n{"verdict":"warn","findings":[{"check":"contrast","severity":"major","note":"grey on grey"}]}\n~~~')
    expect(warn.kind).toBe('warn')
    // A declared pass with a blocker finding is still a block.
    const b = parseVerdict('{"verdict":"pass","findings":[{"check":"overlap","severity":"blocker","note":"button covered"}]}')
    expect(b.kind).toBe('block')
    expect(verdictFails(b)).toBe(true)
  })

  test('malformed answers are unavailable, and unavailable fails the gate', () => {
    for (const bad of [
      'looks fine',
      '{"verdict":"ok","findings":[]}',
      '{"verdict":"pass"}',
      '{"verdict":"pass","findings":[{"check":"vibes","severity":"minor","note":"x"}]}',
    ]) {
      const v = parseVerdict(bad)
      expect(v.kind).toBe('unavailable')
      expect(verdictFails(v)).toBe(true)
    }
    expect(verdictFails({ kind: 'warn', findings: [] })).toBe(false)
  })

  test('vision hook posts an image to an OpenAI-compatible endpoint and fails closed', async () => {
    let seen: unknown = null
    const server = Bun.serve({
      port: 0,
      async fetch(req) {
        seen = await req.json()
        return Response.json({ choices: [{ message: { content: '{"verdict":"block","findings":[{"check":"overflow","severity":"blocker","note":"horizontal scroll"}]}' } }] })
      },
    })
    const base = 'http://127.0.0.1:' + server.port + '/v1'
    const v = await critiqueImage({ baseUrl: base, model: 'test-vlm', allowNonLoopback: false }, Buffer.from('png'), 'cp')
    expect(v.kind).toBe('block')
    const body = seen as { model: string; messages: { content: { type: string }[] }[] }
    expect(body.model).toBe('test-vlm')
    expect(body.messages[0]?.content.map((c) => c.type)).toEqual(['text', 'image_url'])
    server.stop(true)
    const down = await critiqueImage({ baseUrl: base, model: 'm', allowNonLoopback: false }, Buffer.from('png'), 'cp', 2000)
    expect(down.kind).toBe('unavailable')
    const remote = await critiqueImage({ baseUrl: 'https://example.com/v1', model: 'm', allowNonLoopback: false }, Buffer.from('x'), 'cp')
    expect(remote.kind).toBe('unavailable')
  })

  test('defaults to loopback llama-swap', () => {
    expect(visionEndpoint({}).baseUrl).toBe('http://127.0.0.1:8790/v1')
  })
})

describe('transcript', () => {
  test('timestamped transcript follows narration order and the run clock', () => {
    const guide = 'email-sign-in'
    const recipe = parseRecipe(loadYaml(recipeText(guide)))
    const narration = parseNarration(loadYaml(readFileSync(resolve(ROOT, 'docs/guides/narration', guide + '.yaml'), 'utf8')))
    const trace: TraceStep[] = [
      { id: 'email-02', status: 'ok', ms: 2000 },
      { id: 'email-03', status: 'ok', ms: 1500 },
      { id: 'email-04', status: 'skip', ms: 0, reason: 'missing capabilities: email' },
      { id: 'email-05', status: 'skip', ms: 0, reason: 'missing capabilities: email, email-code' },
    ]
    const md = renderTranscript(narration, recipe, trace, { 'email-02/keys@desktop': { kind: 'pass', findings: [] } })
    const committed = readFileSync(resolve(ROOT, 'docs/guides/narration/transcripts', guide + '.md'), 'utf8')
    const ids = (s: string) => [...s.matchAll(/^## (?:\[[^\]]+\] )?(\S+)/gm)].map((m) => m[1])
    expect(ids(md)).toEqual(ids(committed))
    expect(md.startsWith('# ' + narration.title)).toBe(true)
    const intro = narration.steps[0]?.seconds ?? 0
    expect(md).toContain('## [00:00.0 - 00:' + intro.toFixed(1).padStart(4, '0') + '] email-intro')
    expect(md).toContain('*Run:* skip (missing capabilities: email)')
    expect(md).toContain('*Visual:* keys@desktop pass')
    expect(md).toContain('*Trail:* Open the keys page and find the email sign-in option.')
    expect(md).toContain('Recorded span:')
  })
})
