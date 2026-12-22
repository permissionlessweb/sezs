import { describe, expect, test } from 'bun:test'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

import {
  capabilities,
  critiqueImage,
  DEFAULT_PROMPT_DIR,
  fillSlots,
  loadCritiquePrompt,
  loadYaml,
  parseNarration,
  parseRecipe,
  parseVerdict,
  RecipeError,
  renderDocsTranscript,
  renderTranscript,
  toGuideTrail,
  verdictFails,
  visionEndpoint,
  writeDocsTranscript,
  type TraceStep,
} from './trailblaze-qa.ts'

const ROOT = resolve(import.meta.dirname, '../..')

const recipeText = (guide: string) => readFileSync(resolve(ROOT, 'trails/guides', guide, 'recipe.trail.yaml'), 'utf8')
const trailText = (guide: string) => readFileSync(resolve(ROOT, 'trails/guides', guide, 'trail.yaml'), 'utf8')

describe('recipe lowering', () => {
  for (const guide of ['registration-and-purchase', 'email-sign-in'] as const) {
    test(`${guide}: flat sezs.* recipe lowers identically to trail.yaml`, () => {
      type GT = { guide: string; steps: { id: string; requires?: string[]; expect?: string; actions: Record<string, unknown>[] }[] }
      const lowered = toGuideTrail(parseRecipe(loadYaml(recipeText(guide)))) as unknown as GT
      const committed = loadYaml(trailText(guide)) as GT
      expect(lowered.guide).toBe(committed.guide)
      expect(lowered.steps.map((s) => s.id)).toEqual(committed.steps.map((s) => s.id))
      committed.steps.forEach((c, i) => {
        const l = lowered.steps[i]
        expect(l?.requires ?? []).toEqual(c.requires ?? [])
        const want = [...c.actions, ...(c.expect ? [{ waitText: c.expect }] : [])]
          .filter((a) => !('waitMs' in a) && !('scroll' in a))
        const got = (l?.actions ?? []).map((a) => JSON.stringify(a))
        for (const e of want) expect(got).toContain(JSON.stringify(e))
      })
    })
  }

  test('bitchat-ticket-flow recipe parses with bitchat_ble_sim capability and bitchat-dm focus', () => {
    const recipe = parseRecipe(loadYaml(recipeText('bitchat-ticket-flow')))
    expect(recipe.guide).toBe('bitchat-ticket-flow')
    expect(recipe.steps.length).toBe(3)
    expect(recipe.steps[1]?.requires).toEqual(['bitchat_ble_sim'])
    expect(recipe.steps[1]?.focus).toEqual(['bitchat-dm'])
    expect(recipe.steps[2]?.requires).toEqual(['usher', 'bitchat_ble_sim'])
  })

  test('accepts legacy nested config.metadata.sezs for backward compatibility', () => {
    const doc = {
      config: {
        id: 'legacy',
        target: 'sezs',
        description: 'Legacy nested',
        metadata: {
          sezs: {
            guide: 'legacy',
            viewports: 'desktop',
            steps: [{ id: 's1', critique: 'home', focus: 'checkout-payment' }],
          },
        },
      },
      trail: [{ step: 'open', recording: { web: [{ web_navigate: { url: '/tickets' } }] } }],
    }
    const r = parseRecipe(doc)
    expect(r.guide).toBe('legacy')
    expect(r.viewports).toEqual(['desktop'])
    expect(r.steps[0]?.focus).toEqual(['checkout-payment'])
  })

  test('rejects unknown tools, unknown flat keys, and annotation length mismatch', () => {
    const badTool = loadYaml(recipeText('email-sign-in')) as { trail: { recording: { web: unknown[] } }[] }
    badTool.trail[0]!.recording.web.push({ web_hover: { ref: 'a' } })
    expect(() => parseRecipe(badTool as never)).toThrow(RecipeError)

    const mismatch = loadYaml(recipeText('email-sign-in')) as { trail: unknown[] }
    mismatch.trail.pop()
    expect(() => parseRecipe(mismatch as never)).toThrow(RecipeError)

    const badFlat = loadYaml(recipeText('email-sign-in')) as { config: { metadata: Record<string, string> } }
    badFlat.config.metadata['sezs.step.0.bogus'] = 'x'
    expect(() => parseRecipe(badFlat as never)).toThrow(RecipeError)
  })
})

describe('modular visual critique prompts', () => {
  test('composes base rubric with viewport auto-overlay, focus tags, and CLI overrides with deterministic hash', () => {
    const baseDesktop = loadCritiquePrompt({ promptDir: DEFAULT_PROMPT_DIR, viewport: 'desktop' })
    const mobileCheckout = loadCritiquePrompt({
      promptDir: DEFAULT_PROMPT_DIR,
      viewport: 'mobile',
      focusTags: ['checkout-payment'],
    })
    const withExtra = loadCritiquePrompt({
      promptDir: DEFAULT_PROMPT_DIR,
      viewport: 'mobile',
      focusTags: ['checkout-payment'],
      extraOverlays: ['bitchat-dm', 'checkout-payment'], // duplicate deduplicated
    })

    expect(baseDesktop.overlays).toEqual([])
    expect(baseDesktop.prompt).toContain('Light Cone & Focal Point')
    expect(mobileCheckout.overlays).toEqual(['mobile-390', 'checkout-payment'])
    expect(mobileCheckout.prompt).toContain('Mobile 390px Viewport')
    expect(mobileCheckout.prompt).toContain('Checkout & Shielded Payment')
    expect(withExtra.overlays).toEqual(['mobile-390', 'checkout-payment', 'bitchat-dm'])
    expect(baseDesktop.hash).not.toBe(mobileCheckout.hash)
    expect(mobileCheckout.hash).not.toBe(withExtra.hash)
    expect(mobileCheckout.hash).toHaveLength(16)
  })

  test('fails loudly on missing explicit overlay or invalid overlay name', () => {
    expect(() => loadCritiquePrompt({ promptDir: DEFAULT_PROMPT_DIR, extraOverlays: ['does-not-exist'] })).toThrow(RecipeError)
    expect(() => loadCritiquePrompt({ promptDir: DEFAULT_PROMPT_DIR, extraOverlays: ['../etc/passwd'] })).toThrow(RecipeError)
  })
})

describe('visual critique verdicts', () => {
  test('parses pass, warn, block and escalates severity', () => {
    expect(parseVerdict('{"verdict":"pass","findings":[]}')).toEqual({ kind: 'pass', findings: [] })
    const w = parseVerdict('{"verdict":"pass","findings":[{"check":"contrast","severity":"major","note":"dim label"}]}')
    expect(w.kind).toBe('warn')
    expect(verdictFails(w)).toBe(false)
    const b = parseVerdict('result: {"verdict":"warn","findings":[{"check":"clipping","severity":"blocker","note":"CTA cut off"}]}')
    expect(b.kind).toBe('block')
    expect(verdictFails(b)).toBe(true)
  })

  test('fails closed as unavailable on garbage or unknown checks', () => {
    for (const bad of ['looks great!', '{"verdict":"maybe","findings":[]}', '{"verdict":"pass","findings":[{"check":"vibe","severity":"minor","note":"x"}]}']) {
      const v = parseVerdict(bad)
      expect(v.kind).toBe('unavailable')
      expect(verdictFails(v)).toBe(true)
    }
  })

  test('talks to a loopback OpenAI-compatible vision stub with modular prompt and refuses non-loopback', async () => {
    let seenPrompt = ''
    const srv = createServer((req, res) => {
      let body = ''
      req.on('data', (c) => { body += String(c) })
      req.on('end', () => {
        const parsed = JSON.parse(body) as { messages?: { content?: { type: string; text?: string }[] }[] }
        seenPrompt = parsed.messages?.[0]?.content?.find((x) => x.type === 'text')?.text ?? ''
        res.setHeader('content-type', 'application/json')
        res.end(JSON.stringify({ choices: [{ message: { content: '{"verdict":"pass","findings":[]}' } }] }))
      })
    })
    await new Promise<void>((r) => srv.listen(0, '127.0.0.1', r))
    const addr = srv.address() as { port: number }
    const base = `http://127.0.0.1:${addr.port}/v1`
    const bundle = loadCritiquePrompt({ viewport: 'mobile', focusTags: ['bitchat-dm'] })
    const ok = await critiqueImage({ baseUrl: base, model: 'm', allowNonLoopback: false }, Buffer.from('png'), 'cp', 5000, bundle)
    expect(ok).toEqual({ kind: 'pass', findings: [] })
    expect(seenPrompt).toContain('BitChat BLE / Sealed Chat')
    expect(seenPrompt).toContain('Checkpoint: cp')
    await new Promise<void>((r) => srv.close(() => r()))

    const down = await critiqueImage({ baseUrl: base, model: 'm', allowNonLoopback: false }, Buffer.from('png'), 'cp', 2000, bundle)
    expect(down.kind).toBe('unavailable')
    const remote = await critiqueImage({ baseUrl: 'https://example.com/v1', model: 'm', allowNonLoopback: false }, Buffer.from('x'), 'cp', 2000, bundle)
    expect(remote.kind).toBe('unavailable')
  })

  test('defaults to loopback llama-swap', () => {
    expect(visionEndpoint({}).baseUrl).toBe('http://127.0.0.1:8790/v1')
  })
})

describe('docs-artifact recording parity & capabilities', () => {
  for (const guide of ['email-sign-in', 'registration-and-purchase', 'bitchat-ticket-flow'] as const) {
    test(`${guide}: renderDocsTranscript matches scripts/guides/transcript.py byte-for-byte`, () => {
      const narration = parseNarration(loadYaml(readFileSync(resolve(ROOT, 'docs/guides/narration', `${guide}.yaml`), 'utf8')))
      const rendered = renderDocsTranscript(narration)
      const committed = readFileSync(resolve(ROOT, 'docs/guides/narration/transcripts', `${guide}.md`), 'utf8')
      expect(rendered).toBe(committed)
    })
  }

  test('fillSlots + writeDocsTranscript exercise real docs artifact paths without corrupting YAML', () => {
    const tmp = mkdtempSync(join(tmpdir(), 'sezs-docs-parity-'))
    try {
      const narDir = join(tmp, 'docs/guides/narration')
      const shotsDir = join(tmp, 'raw-shots')
      mkdirSync(narDir, { recursive: true })
      mkdirSync(shotsDir, { recursive: true })
      const srcYaml = readFileSync(resolve(ROOT, 'docs/guides/narration/bitchat-ticket-flow.yaml'), 'utf8')
      writeFileSync(join(narDir, 'bitchat-ticket-flow.yaml'), srcYaml)
      writeFileSync(join(shotsDir, 'bitchat-02-desktop.png'), Buffer.from('PNG-DESKTOP'))
      writeFileSync(join(shotsDir, 'bitchat-02-mobile.png'), Buffer.from('PNG-MOBILE'))

      const count = fillSlots('bitchat-ticket-flow', shotsDir, tmp)
      expect(count).toBe(2)
      expect(existsSync(join(tmp, 'docs/guides/shots/bitchat-ticket-flow/bitchat-02-desktop.png'))).toBe(true)
      expect(existsSync(join(tmp, 'docs/guides/shots/bitchat-ticket-flow/bitchat-02-mobile.png'))).toBe(true)

      const updatedYaml = readFileSync(join(narDir, 'bitchat-ticket-flow.yaml'), 'utf8')
      expect(updatedYaml.match(/status: captured/g)?.length).toBe(2)
      // Uncaptured steps remain placeholder
      expect(updatedYaml.match(/status: placeholder/g)?.length).toBe(4)

      const narration = parseNarration(loadYaml(updatedYaml))
      const writtenPath = writeDocsTranscript('bitchat-ticket-flow', narration, tmp)
      expect(existsSync(writtenPath)).toBe(true)
      expect(readFileSync(writtenPath, 'utf8')).toBe(renderDocsTranscript(narration))
    } finally {
      rmSync(tmp, { recursive: true, force: true })
    }
  })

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

  test('capabilities probes bitchat_ble_sim on loopback event runtime', async () => {
    const srv = createServer((req, res) => {
      if (req.url === '/v1/bitchat/sim/status') {
        res.setHeader('content-type', 'application/json')
        res.end(JSON.stringify({ ok: true, capability: 'bitchat_ble_sim' }))
        return
      }
      res.statusCode = 404
      res.end()
    })
    await new Promise<void>((r) => srv.listen(0, '127.0.0.1', r))
    const addr = srv.address() as { port: number }
    const caps = await capabilities('http://127.0.0.1:1', {
      SEZS_EVENT_RUNTIME: `http://127.0.0.1:${addr.port}`,
      SEZS_TRAIL_TICKET_URI: '1',
    })
    await new Promise<void>((r) => srv.close(() => r()))
    expect(caps.has('bitchat_ble_sim')).toBe(true)
    expect(caps.has('ticket-uri')).toBe(true)
  })
})
