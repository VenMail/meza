package common

// Forbidden dependencies for ingest workers. Listed here (and cross-checked
// by `.github/workflows/budgets.yml`) as a developer-visible reminder of
// the policy in `docs/10-non-goals.md`:
//
//   * WhatsApp: Cloud API only. Never unofficial clients.
//   * Telegram: deferred post-v1; no MTProto libraries.
//   * Scraping: no HTML-scraping of messaging platforms.
//
// The list is intentionally copy-pasted from the CI check so both are
// discoverable at the same grep. Changes require an ADR.
//
//nolint:unused // This is a documentation constant, not runtime code.
var ForbiddenDependencies = []string{
	// WhatsApp unofficial
	"github.com/tulir/whatsmeow",
	"github.com/mau.fi/whatsmeow",
	"baileys",
	"whatsapp-web",
	// Telegram
	"telethon",
	"pyrogram",
	"github.com/gotd/td",   // MTProto-based; re-evaluate only via ADR
	"github.com/xelaj/mtproto",
	// Generic scraping surfaces we don't want ambiently available
	"github.com/chromedp/chromedp",
	"github.com/playwright-community/playwright-go",
}
