/**
 * Component policy: which bucket/prefix a component may publish to, and which
 * scope an action needs. Kept pure so the broker and the CLI agree.
 */

export const STATIC_BUCKET = 'sezs-static'
export const RUNTIME_BUCKET = 'releases'

export const COMPONENTS = {
  'sezs-app': {
    kind: 'static',
    bucket: STATIC_BUCKET,
    root: 'sites/permissionless.money/alpha/sezs/r/',
    channel: 'beta',
  },
  'sezs-docs': {
    kind: 'static',
    bucket: STATIC_BUCKET,
    root: 'sites/permissionless.money/alpha/sezs/docs/r/',
    channel: 'beta',
  },
  // The permissionless.money site itself (pages, lib, public, locales, alpha/*),
  // served by the allow-listed locations in permissionless.money.conf.
  'permissionless-site': {
    kind: 'static',
    bucket: STATIC_BUCKET,
    root: 'sites/permissionless.money/site/r/',
    channel: 'beta',
  },
  // Runtime binaries: bucket `releases`, key `sezs/<version>/…`
  // (S3-LAYOUT: repo name first), i.e. `releases/sezs/<version>/` in the docs.
  'sezs-server': { kind: 'runtime', bucket: RUNTIME_BUCKET, root: 'sezs/' },
  'sezs-outpost': { kind: 'runtime', bucket: RUNTIME_BUCKET, root: 'sezs/' },
  'sezs-frost-payroll': { kind: 'runtime', bucket: RUNTIME_BUCKET, root: 'sezs/' },
}

export const CHANNELS = ['canary', 'beta', 'stable']

export const promoteScope = (channel) => `promote:${channel}`
export const UPLOAD_SCOPE = 'upload'

export function componentPolicy(component) {
  const p = COMPONENTS[component]
  if (!p) throw new Error(`unknown component: ${component}`)
  return p
}

/** Static releases nest one version directory under the component root. */
export function expectedPrefix(component, version) {
  const p = componentPolicy(component)
  return `${p.root}${version}`
}

export function checkTarget({ component, kind, target, version }) {
  const p = componentPolicy(component)
  if (kind !== p.kind) return `component ${component} is ${p.kind}, manifest says ${kind}`
  if (target.bucket !== p.bucket) return `bucket must be ${p.bucket} for ${component}`
  const want = expectedPrefix(component, version)
  if (target.prefix !== want) return `prefix must be ${want}`
  if (target.prefix.includes('..')) return 'prefix must not contain ..'
  return null
}

/** A manifest may only carry scope the component supports. */
export function checkScope({ component, scope }) {
  const p = componentPolicy(component)
  const allowed = new Set([UPLOAD_SCOPE])
  if (p.kind === 'static') CHANNELS.forEach((c) => allowed.add(promoteScope(c)))
  else CHANNELS.forEach((c) => allowed.add(promoteScope(c)))
  const bad = scope.filter((s) => !allowed.has(s))
  return bad.length ? `unknown scope for ${component}: ${bad.join(', ')}` : null
}

/** Does this signature authorize `action`? */
export function scopeCovers(scope, action) {
  return scope.includes(action)
}

/** A beta-only signature cannot move stable, and neither can it touch canary. */
export function promoteAllowed(scope, channel) {
  return scope.includes(promoteScope(channel))
}
