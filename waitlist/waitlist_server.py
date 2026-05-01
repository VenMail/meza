#!/usr/bin/env python3
"""Mezaam waitlist backend — stdlib only, no pip required.

Endpoints:
  POST /api/waitlist        { email, name? } → { ok, position, freeYear, already }
  GET  /api/waitlist/count  → { count }

Storage: SQLite at DB_PATH.
Email:   SMTP via pxa.mail.venmail.io with STARTTLS.
"""

import json
import sqlite3
import smtplib
import sys
import os
from http.server import HTTPServer, BaseHTTPRequestHandler
from email.mime.text import MIMEText
from email.mime.multipart import MIMEMultipart
from datetime import datetime

PORT       = int(os.environ.get('WAITLIST_PORT', 9050))
DB_PATH    = os.environ.get('WAITLIST_DB', '/var/www/mezaam-waitlist/signups.db')

SMTP_HOST  = os.environ.get('SMTP_HOST', 'pxa.mail.venmail.io')
SMTP_PORT  = int(os.environ.get('SMTP_PORT', 25))
SMTP_USER  = os.environ.get('SMTP_USER')
SMTP_PASS  = os.environ.get('SMTP_PASS')
NOTIFY_TO  = os.environ.get('NOTIFY_TO', 'c.opata@cloudspacetechs.com')
FROM_ADDR  = os.environ.get('FROM_ADDR', 'Mezaam Waitlist <waitlist@mezaam.com>')

FREE_LIMIT = 100


# ── Database ──────────────────────────────────────────────────────────────────

def init_db():
    con = sqlite3.connect(DB_PATH)
    con.execute('''
        CREATE TABLE IF NOT EXISTS signups (
            id    INTEGER PRIMARY KEY AUTOINCREMENT,
            email TEXT    UNIQUE NOT NULL,
            name  TEXT,
            ts    TEXT    NOT NULL
        )
    ''')
    con.commit()
    con.close()


def insert_signup(email: str, name: str) -> tuple[int, bool]:
    """Insert signup. Returns (position, already_existed)."""
    con = sqlite3.connect(DB_PATH)
    try:
        cur = con.execute(
            'INSERT INTO signups (email, name, ts) VALUES (?, ?, ?)',
            (email, name, datetime.utcnow().isoformat())
        )
        position = cur.lastrowid
        con.commit()
        return position, False
    except sqlite3.IntegrityError:
        row = con.execute(
            'SELECT id FROM signups WHERE email = ?', (email,)
        ).fetchone()
        return (row[0] if row else 0), True
    finally:
        con.close()


def get_count() -> int:
    con = sqlite3.connect(DB_PATH)
    try:
        row = con.execute('SELECT COUNT(*) FROM signups').fetchone()
        return row[0] if row else 0
    finally:
        con.close()


# ── Email ─────────────────────────────────────────────────────────────────────

def send_notification(email: str, name: str, position: int):
    free = position <= FREE_LIMIT
    tag  = '🎉 ' if free else ''

    subject = f'{tag}Mezaam Waitlist #{position} — {email}'
    body = (
        f'{tag}New Mezaam waitlist signup!\n\n'
        f'Position : #{position}\n'
        f'Email    : {email}\n'
        f'Name     : {name or "(not given)"}\n'
        f'Time     : {datetime.utcnow().isoformat()} UTC\n'
    )
    if free:
        body += f'\n✅ First {FREE_LIMIT} — qualifies for 1 year free Pro subscription!\n'

    msg = MIMEText(body, 'plain', 'utf-8')
    msg['Subject'] = subject
    msg['From']    = FROM_ADDR
    msg['To']      = NOTIFY_TO

    with smtplib.SMTP(SMTP_HOST, SMTP_PORT, timeout=12) as s:
        s.ehlo()
        try:
            s.starttls()
            s.ehlo()
        except Exception:
            pass  # fall back to plain if STARTTLS unavailable
        s.login(SMTP_USER, SMTP_PASS)
        s.sendmail(FROM_ADDR, [NOTIFY_TO], msg.as_string())


def send_confirmation(email: str, name: str, position: int):
    """Send confirmation email to the person who signed up."""
    free      = position <= FREE_LIMIT
    first_name = name.split()[0] if name else 'there'

    if free:
        subject = f"You're #{position} — Mezaam saved you a free year"
        body = (
            f"Hi {first_name},\n\n"
            f"You made it into the first 100. When Mezaam launches, "
            f"you'll get 1 full year of Pro — on us.\n\n"
            f"No card required. No catch. We'll email you the moment it's ready.\n\n"
            f"— The Mezaam team\n\n"
            f"---\n"
            f"Mezaam · The first assistant that truly understands your inbox.\n"
            f"From the founders of Venmail\n"
        )
    else:
        subject = f"You're #{position} on the Mezaam waitlist"
        body = (
            f"Hi {first_name},\n\n"
            f"You're #{ position} on the Mezaam waitlist. "
            f"We'll reach out as soon as access opens up.\n\n"
            f"— The Mezaam team\n\n"
            f"---\n"
            f"Mezaam · The first assistant that truly understands your inbox.\n"
            f"From the founders of Venmail\n"
        )

    msg = MIMEText(body, 'plain', 'utf-8')
    msg['Subject'] = subject
    msg['From']    = FROM_ADDR
    msg['To']      = email

    with smtplib.SMTP(SMTP_HOST, SMTP_PORT, timeout=12) as s:
        s.ehlo()
        try:
            s.starttls()
            s.ehlo()
        except Exception:
            pass
        s.login(SMTP_USER, SMTP_PASS)
        s.sendmail(FROM_ADDR, [email], msg.as_string())


# ── HTTP handler ──────────────────────────────────────────────────────────────

class Handler(BaseHTTPRequestHandler):

    def log_message(self, fmt, *args):  # silence default access log
        pass

    # CORS headers for all responses
    def _cors(self):
        self.send_header('Access-Control-Allow-Origin',  '*')
        self.send_header('Access-Control-Allow-Methods', 'GET, POST, OPTIONS')
        self.send_header('Access-Control-Allow-Headers', 'Content-Type')

    def do_OPTIONS(self):
        self.send_response(204)
        self._cors()
        self.end_headers()

    def do_GET(self):
        if self.path == '/api/waitlist/count':
            self._json(200, {'count': get_count()})
        elif self.path in ('/', '/health'):
            self._json(200, {'ok': True})
        else:
            self._json(404, {'error': 'not found'})

    def do_POST(self):
        if self.path != '/api/waitlist':
            self._json(404, {'error': 'not found'})
            return

        length = int(self.headers.get('Content-Length', 0))
        raw    = self.rfile.read(length)
        try:
            data = json.loads(raw)
        except Exception:
            self._json(400, {'error': 'invalid JSON'})
            return

        email = (data.get('email') or '').strip().lower()
        name  = (data.get('name')  or '').strip()

        # Basic email validation
        if not email or '@' not in email or '.' not in email.split('@')[-1]:
            self._json(400, {'error': 'Invalid email address.'})
            return

        position, already = insert_signup(email, name)
        free = position <= FREE_LIMIT

        if not already:
            # Fire-and-forget emails (errors logged, never crash the handler)
            for fn, args in [
                (send_notification,  (email, name, position)),
                (send_confirmation,  (email, name, position)),
            ]:
                try:
                    fn(*args)
                except Exception as exc:
                    print(f'[email] {fn.__name__} failed: {exc}', file=sys.stderr)

        self._json(200, {
            'ok':       True,
            'position': position,
            'already':  already,
            'freeYear': free,
        })

    def _json(self, status: int, data: dict):
        body = json.dumps(data).encode('utf-8')
        self.send_response(status)
        self._cors()
        self.send_header('Content-Type',   'application/json')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)


# ── Entry point ───────────────────────────────────────────────────────────────

if __name__ == '__main__':
    init_db()
    srv = HTTPServer(('127.0.0.1', PORT), Handler)
    print(f'Mezaam waitlist server listening on 127.0.0.1:{PORT}', flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        print('\nStopped.')
