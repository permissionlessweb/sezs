import { Link } from 'vocs'

// Internal links go through Link (the Waku router), like the sidebar and top nav:
// a plain <a> here reloads the whole document.
export function SidebarHeader() {
  return (
    <Link to="/" className="sez-brand">
      <img className="sez-brand-mark sez-brand-mark--dark" src="/alpha/sezs/docs/sez-mark.svg" alt="" />
      <img className="sez-brand-mark sez-brand-mark--light" src="/alpha/sezs/docs/sez-mark-light.svg" alt="" />
      <span className="sez-brand-word">
        <span>SPEAKEZ</span>
        <span className="sez-brand-dot">·</span>
        <span>SESSIONS</span>
      </span>
    </Link>
  )
}

export function Footer() {
  return (
    <div className="sezs-docs-footer">
      <Link to="/disclaimers">Disclaimers</Link>
      <a href="https://permissionless.money/alpha/sezs/">permissionless.money/alpha/sezs/</a>
      <span className="sezs-docs-footer-note">SPEAKEZ · SESSIONS · one room, one light</span>
    </div>
  )
}
