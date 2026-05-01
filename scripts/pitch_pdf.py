"""
Mezaam pitch deck PDF — built from scratch with Meza's brand DNA.

Master-salesman structure: open on truth -> twist the knife -> reveal the
moment -> show the product -> prove the business -> invite them in.

Meza is alive across the deck: smiles on every slide, eyes shift based on
slide position (left->right gaze progression through the narrative), and
the sphere appears subtly on every page — a quiet presence.

Design system from the landing page / app:
  void    #0b0705   slide bg
  surface #181110   card fill
  raised  #241e18   elevated card
  ink     #f5ede0   primary text (warm cream)
  muted   #9a8f82   secondary text
  subtle  #5a4e44   tertiary / disabled
  ember   #ff8a3d   primary accent
  coral   #ff7b6b   warm highlight
  gold    #ffc94d   premium / numbers
  emerald #6fb091   positive
"""

import matplotlib
matplotlib.use('Agg')
import matplotlib.pyplot as plt
import matplotlib.patches as patches
from matplotlib.patches import Circle, FancyBboxPatch, Arc
from matplotlib.backends.backend_pdf import PdfPages
import numpy as np

# ── Design tokens ─────────────────────────────────────────────────────────────
VOID    = '#0b0705'
SURFACE = '#181110'
RAISED  = '#241e18'
INK     = '#f5ede0'
MUTED   = '#9a8f82'
SUBTLE  = '#5a4e44'
EMBER   = '#ff8a3d'
CORAL   = '#ff7b6b'
GOLD    = '#ffc94d'
EMERALD = '#6fb091'

W, H = 16, 9
DPI  = 150

# Gaze direction per slide index (0..9). Matplotlib Y-up: +y = look up.
# Each gaze points from the sphere toward the slide's content.
# Range [-1, 1]; +x = right, +y = up.
SLIDE_GAZE = [
    ( 0.30,  0.00),   # 1 cover — sphere left, copy on right → look RIGHT
    (-0.55,  0.00),   # 2 truth — sphere right, copy on left → look LEFT
    (-0.55, -0.55),   # 3 numbers — sphere TR, stats below → look DOWN-LEFT
    (-0.55, -0.55),   # 4 timing — sphere TR, cards below → look DOWN-LEFT
    ( 0.55,  0.00),   # 5 meet meza — sphere left, dialogue right → look RIGHT
    (-0.55, -0.55),   # 6 product — sphere TR, pillars below → look DOWN-LEFT
    (-0.55, -0.55),   # 7 traction — sphere TR, content below → look DOWN-LEFT
    (-0.55, -0.55),   # 8 business — sphere TR, tiers below → look DOWN-LEFT
    ( 0.55,  0.00),   # 9 market — sphere centre of rings, labels on right
    (-0.55,  0.00),   # 10 ask — sphere right, all content on left → look LEFT
]

# ── Drawing helpers ───────────────────────────────────────────────────────────

def new_slide():
    fig = plt.figure(figsize=(W, H), facecolor=VOID)
    ax  = fig.add_axes([0, 0, 1, 1])
    ax.set_xlim(0, W)
    ax.set_ylim(0, H)
    ax.set_aspect('equal')
    ax.axis('off')
    ax.set_facecolor(VOID)

    ax.add_patch(patches.Rectangle((0, H - 0.06), W, 0.06, color=EMBER, zorder=10))
    for r, a in [(5.5, 0.015), (3.5, 0.025), (2.0, 0.04)]:
        ax.add_patch(patches.Ellipse((W*0.5, 0), r*2.6, r, color=EMBER, alpha=a, zorder=0))
    return fig, ax


def meza_sphere(ax, cx, cy, radius, alpha=1.0, zorder=5, gaze=(0.0, 0.0),
                 smile_intensity=0.5):
    """Meza — faithful reproduction of the landing-page _MezaPainter.

    Proportions match the HTML/Canvas reference:
      eye_rx = r*0.10,  eye_ry = r*0.13
      eye centre at (cx ± r*0.28, cy + r*0.14)   (matplotlib Y-up)
      mouth endpoints at cy - r*0.22, dipping DOWN in the middle (smile)

    gaze: (gx, gy) in [-1, 1] — pupil offset direction.
    smile_intensity: 0..1 — how pronounced the smile curve is.
    """
    coral = np.array([0xff/255, 0x7b/255, 0x6b/255])
    ember = np.array([0xff/255, 0x8a/255, 0x3d/255])
    gold  = np.array([0xff/255, 0xc9/255, 0x4d/255])

    # Outer ambient glow
    for gr, ga in [(radius*1.75, 0.09), (radius*1.40, 0.14), (radius*1.15, 0.18)]:
        ax.add_patch(Circle((cx, cy), gr, color=EMBER,
                             alpha=ga*alpha, zorder=zorder-1))

    # Gradient body — coral (top) -> ember (mid) -> gold (bottom)
    # In matplotlib Y-up: top of sphere is y > cy, bottom is y < cy.
    # Draw as concentric circles so the centre colour sits on top.
    n = 90
    for i in range(n, -1, -1):
        t  = i / n   # 0=centre, 1=edge
        r_i = radius * t
        if t < 0.5:
            col = coral + (ember - coral) * (t * 2)
        else:
            col = ember + (gold - ember) * ((t - 0.5) * 2)
        ax.add_patch(Circle((cx, cy), r_i, color=tuple(col),
                             alpha=alpha, zorder=zorder))

    # Specular catch-light — soft gradient fade, placed high above the eyes
    # (simulates the landing page's radial-gradient highlight).
    hl_cx = cx - radius * 0.22
    hl_cy = cy + radius * 0.48
    for r_factor, a_factor in [(0.22, 0.035), (0.15, 0.055), (0.09, 0.08)]:
        ax.add_patch(Circle((hl_cx, hl_cy),
                             radius * r_factor,
                             color='white',
                             alpha=a_factor * alpha,
                             zorder=zorder+1))

    # ── Eyes — match landing page size (0.10 × 0.13) ──
    gx = np.clip(gaze[0], -1.0, 1.0) * radius * 0.10
    gy = np.clip(gaze[1], -1.0, 1.0) * radius * 0.06
    # Eye centre: matplotlib Y-up, so + offset means upper in the face
    eye_y  = cy + radius * 0.14
    eye_rx = radius * 0.10
    eye_ry = radius * 0.13

    for ex_base in [cx - radius*0.28, cx + radius*0.28]:
        ex_c = ex_base + gx
        ey_c = eye_y  + gy
        # Pupil
        ax.add_patch(patches.Ellipse((ex_c, ey_c),
                                      eye_rx*2, eye_ry*2,
                                      color='#1a1210', alpha=0.92*alpha,
                                      zorder=zorder+2))
        # Catch-light — small white highlight on upper-left of pupil
        ax.add_patch(patches.Ellipse(
            (ex_c - eye_rx*0.30, ey_c + eye_ry*0.35),
            eye_rx*0.70, eye_ry*0.45,
            color='white', alpha=0.35*alpha, zorder=zorder+3))

    # ── Smile — endpoints at corners, middle DIPS DOWN (Y-up means − sin) ──
    # Landing page: mouth_y at cy + r*0.22 (canvas Y-down) → cy − r*0.22 (Y-up)
    mouth_y_base = cy - radius * 0.22
    mouth_half_w = radius * 0.30
    smile_depth  = radius * (0.06 + 0.05 * smile_intensity)

    mx = np.linspace(cx - mouth_half_w, cx + mouth_half_w, 80)
    # Half-ellipse below the base line → corners at y=base, middle at y=base-depth
    t_param = np.linspace(0, np.pi, 80)
    my = mouth_y_base - smile_depth * np.sin(t_param)

    ax.plot(mx, my,
            color='#1a1210', lw=max(1.4, radius*0.055),
            alpha=0.90*alpha, solid_capstyle='round', zorder=zorder+2)


def icon_memory(ax, cx, cy, r, color=EMBER, zorder=15):
    for ri, alpha in [(r, 0.5), (r*0.65, 0.7), (r*0.35, 1.0)]:
        ax.add_patch(Circle((cx, cy), ri, facecolor='none',
                             edgecolor=color, linewidth=1.5, alpha=alpha, zorder=zorder))
    for angle in [0, 120, 240]:
        rad = np.radians(angle)
        nx, ny = cx + r*np.cos(rad), cy + r*np.sin(rad)
        ax.add_patch(Circle((nx, ny), r*0.15, color=color, zorder=zorder+1))
        ax.plot([cx, nx*0.55+cx*0.45], [cy, ny*0.55+cy*0.45],
                color=color, lw=1, alpha=0.5, zorder=zorder)
    ax.add_patch(Circle((cx, cy), r*0.12, color=color, zorder=zorder+2))


def icon_voice(ax, cx, cy, r, color=CORAL, zorder=15):
    mic_w, mic_h = r*0.55, r*0.85
    ax.add_patch(FancyBboxPatch((cx - mic_w/2, cy - mic_h/2 + r*0.1),
                                 mic_w, mic_h,
                                 boxstyle=f'round,pad=0,rounding_size={mic_w*0.5}',
                                 facecolor=color, edgecolor='none',
                                 alpha=0.9, zorder=zorder))
    arc_r = r * 0.72
    arc = Arc((cx, cy - mic_h/2 + r*0.1), arc_r*2, arc_r*2,
              angle=0, theta1=200, theta2=340,
              color=color, linewidth=2, zorder=zorder)
    ax.add_patch(arc)
    ax.plot([cx, cx], [cy - mic_h/2 + r*0.1 - arc_r*0.65, cy - r*0.90],
            color=color, lw=2, zorder=zorder)
    ax.plot([cx - r*0.3, cx + r*0.3], [cy - r*0.90, cy - r*0.90],
            color=color, lw=2, zorder=zorder, solid_capstyle='round')


def icon_proactive(ax, cx, cy, r, color=GOLD, zorder=15):
    bell_x, bell_y = [], []
    for angle in np.linspace(np.pi, 0, 40):
        bell_x.append(cx + r * 0.65 * np.cos(angle))
        bell_y.append(cy + r * 0.75 * np.sin(angle))
    bell_x = [cx - r*0.65] + bell_x + [cx + r*0.65, cx - r*0.65]
    bell_y = [cy - r*0.55] + bell_y + [cy - r*0.55, cy - r*0.55]
    ax.fill(bell_x, bell_y, color=color, alpha=0.9, zorder=zorder)
    ax.add_patch(Circle((cx, cy - r*0.72), r*0.14, color=color, zorder=zorder))
    ax.plot([cx, cx], [cy + r*0.72, cy + r*0.90], color=color, lw=2, zorder=zorder)
    ax.add_patch(Circle((cx + r*0.50, cy + r*0.62), r*0.22, color=EMBER, zorder=zorder+1))


def section_label(ax, x, y, text, color=EMBER, size=8.5, zorder=20):
    spaced = '  '.join(text)
    ax.add_patch(Circle((x - 0.22, y - 0.17), 0.055, color=EMBER, zorder=zorder))
    ax.text(x, y, spaced, color=color, fontsize=size, fontweight='bold',
            fontfamily='monospace', ha='left', va='top', zorder=zorder)


def card(ax, x, y, w, h, color=SURFACE, radius=0.22, zorder=5,
          border_color=None, border_lw=1.0):
    ax.add_patch(FancyBboxPatch((x, y), w, h,
                                 boxstyle=f'round,pad=0,rounding_size={radius}',
                                 facecolor=color, edgecolor=border_color or 'none',
                                 linewidth=border_lw if border_color else 0,
                                 zorder=zorder))


def ember_line(ax, x, y, length, lw=0.05, zorder=15, color=EMBER):
    ax.add_patch(patches.Rectangle((x, y), length, lw, color=color, zorder=zorder))


def bullet(ax, x, y, text, color=MUTED, size=11.5, accent=EMBER, zorder=20):
    ax.add_patch(patches.Rectangle((x, y + size/72*0.35), 0.08, 0.08,
                                    color=accent, zorder=zorder))
    ax.text(x + 0.22, y, text, color=color, fontsize=size,
            fontfamily='sans-serif', ha='left', va='top', zorder=zorder)


def slide_number(ax, idx, total=10):
    """Subtle slide number bottom-left."""
    ax.text(0.35, 0.32, f'{idx:02d} / {total:02d}',
            color=SUBTLE, fontsize=9, fontweight='bold',
            fontfamily='monospace', ha='left', va='bottom', zorder=20)


def save_and_close(fig, pdf):
    pdf.savefig(fig, dpi=DPI, bbox_inches='tight', facecolor=VOID)
    plt.close(fig)


# ══════════════════════════════════════════════════════════════════════════════
#  SLIDES
# ══════════════════════════════════════════════════════════════════════════════

def slide_cover(pdf):
    """Slide 1: Cover."""
    fig, ax = new_slide()

    meza_sphere(ax, 3.6, 4.6, 2.7, gaze=SLIDE_GAZE[0], smile_intensity=0.55)

    # ── Subtle cue: tiny whisper bubble from Meza ──
    # A near-invisible "hi." that only shows up if you look — a greeting
    # tucked beside the sphere's mouth, echoing the voice-first product soul.
    wb_cx, wb_cy, wb_w, wb_h = 6.35, 3.10, 0.85, 0.45
    card(ax, wb_cx, wb_cy, wb_w, wb_h, SURFACE, radius=0.18, zorder=14,
         border_color=EMBER, border_lw=0.6)
    # Tail (tiny triangle pointing back toward Meza)
    ax.add_patch(patches.Polygon(
        [[wb_cx + 0.08, wb_cy + 0.12],
         [wb_cx - 0.18, wb_cy + 0.22],
         [wb_cx + 0.08, wb_cy + 0.28]],
        closed=True, facecolor=SURFACE, edgecolor=EMBER,
        linewidth=0.6, zorder=14))
    ax.text(wb_cx + wb_w/2, wb_cy + wb_h/2, 'hi.',
            color=EMBER, fontsize=10, fontweight='bold',
            fontfamily='sans-serif', ha='center', va='center',
            style='italic', zorder=15, alpha=0.85)

    # Wordmark
    ax.text(7.0, 8.05, 'Mezaam', color=EMBER, fontsize=60, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='top', zorder=20)

    # Tagline
    ax.text(7.0, 6.75,
            'The email companion\nthat remembers — so you never have to.',
            color=INK, fontsize=22, fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.4)

    # Subtitle
    ax.text(7.0, 5.2,
            'Voice-first  ·  Memory-native',
            color=MUTED, fontsize=14, fontfamily='sans-serif',
            ha='left', va='top', zorder=20)
    ax.text(7.0, 4.8,
            'Built for the people who matter.',
            color=MUTED, fontsize=14, fontfamily='sans-serif',
            ha='left', va='top', zorder=20)

    ember_line(ax, 7.0, 4.2, 5.5)

    # Round metadata — prominent
    ax.text(7.0, 3.95,
            'PRE-SEED  ·  $1M',
            color=GOLD, fontsize=15, fontweight='bold',
            fontfamily='monospace', ha='left', va='top', zorder=20)

    # Domain + founder line at bottom
    ax.text(7.0, 0.55, 'meza.brainpad.me',
            color=EMBER, fontsize=14, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='bottom', zorder=20)
    ax.text(W - 0.4, 0.55, 'From the founders of Venmail',
            color=SUBTLE, fontsize=10, fontfamily='sans-serif',
            ha='right', va='bottom', zorder=20)

    save_and_close(fig, pdf)


def slide_truth(pdf):
    """Slide 2: The single truth."""
    fig, ax = new_slide()

    section_label(ax, 0.6, 8.55, 'THE TRUTH NOBODY TALKS ABOUT')

    # Big headline — compact to leave room
    ax.text(0.6, 7.85,
            'Your inbox has known\neveryone you love\nfor 25 years.',
            color=INK, fontsize=42, fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.16)

    # Secondary ember statement
    ax.text(0.6, 4.25,
            'It has never once worked for you.',
            color=EMBER, fontsize=28, fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20)

    ember_line(ax, 0.6, 3.75, 9.0, lw=0.05)

    # Body text — contained in left column only (no sphere overlap)
    ax.text(0.6, 3.45,
            'Every relationship. Every deal. Every person you meant to reach back to.\n'
            'All of it flows through email — the most personal dataset you own.\n\n'
            'For 25 years, every email client did exactly one thing:\n'
            'made the list longer and called it a feature.',
            color=MUTED, fontsize=13, fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.65)

    # Right column — Meza presence, well clear of text
    meza_sphere(ax, 13.7, 4.3, 1.4, alpha=0.55, gaze=SLIDE_GAZE[1])
    ax.text(13.7, 2.4, 'Until now.',
            color=EMBER, fontsize=16, fontweight='bold',
            fontfamily='sans-serif', ha='center', va='top',
            style='italic', zorder=20)

    slide_number(ax, 2)
    save_and_close(fig, pdf)


def slide_numbers(pdf):
    """Slide 3: The scale."""
    fig, ax = new_slide()

    section_label(ax, 0.6, 8.55, 'THE SCALE OF THE PROBLEM')

    ax.text(0.6, 7.85,
            'The numbers are brutal.\nThe tool has not moved.',
            color=INK, fontsize=36, fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.2)

    # Stat cards + right callout — all at same baseline
    stats = [
        (CORAL, '4 hrs',  'lost to inbox management\nevery day, per person'),
        (GOLD,  '$1.8T',  'lost annually to email\ninefficiency, globally'),
        (EMBER, '4.6B',   'email users worldwide.\nNone served by AI-native.'),
    ]
    card_w, card_h = 3.60, 3.1
    xs = [0.45, 4.25, 8.05]
    y_card = 1.1

    for i, (accent, num, lbl) in enumerate(stats):
        cx = xs[i]
        card(ax, cx, y_card, card_w, card_h, SURFACE, zorder=8)
        ax.add_patch(patches.Rectangle((cx, y_card + card_h - 0.07),
                                        card_w, 0.07, color=accent, zorder=9))
        ax.text(cx + card_w/2, y_card + card_h - 0.55,
                num, color=accent, fontsize=42, fontweight='bold',
                fontfamily='sans-serif', ha='center', va='top', zorder=20)
        ax.text(cx + card_w/2, y_card + 1.25,
                lbl, color=MUTED, fontsize=11, fontfamily='sans-serif',
                ha='center', va='top', zorder=20, linespacing=1.5)

    # Right callout card — aligned with stat cards
    rx = 11.85
    rw = 3.60
    card(ax, rx, y_card, rw, card_h, RAISED, zorder=8)
    ax.add_patch(patches.Rectangle((rx, y_card + card_h - 0.07),
                                    rw, 0.07, color=GOLD, zorder=9))
    ax.text(rx + rw/2, y_card + card_h - 0.55,
            '347B', color=GOLD, fontsize=42, fontweight='bold',
            fontfamily='sans-serif', ha='center', va='top', zorder=20)
    ax.text(rx + rw/2, y_card + 1.70,
            'emails sent every day.',
            color=MUTED, fontsize=11, fontfamily='sans-serif',
            ha='center', va='top', zorder=20)
    ember_line(ax, rx + 0.3, y_card + 1.40, rw - 0.6, lw=0.03, color=SUBTLE)
    ax.text(rx + rw/2, y_card + 1.20,
            'Zero with real AI.',
            color=EMBER, fontsize=11, fontweight='bold',
            fontfamily='sans-serif', ha='center', va='top', zorder=20)

    # Small Meza sphere top-right (standardised position, no card overlap)
    meza_sphere(ax, 14.9, 8.00, 0.55, alpha=0.85, gaze=SLIDE_GAZE[2])

    # Kicker — bottom
    ax.text(W/2, 0.55,
            '"Broken for 25 years. Not because no one noticed — because no one had the tools."',
            color=SUBTLE, fontsize=10.5, fontfamily='sans-serif',
            ha='center', va='bottom', zorder=20, style='italic')

    slide_number(ax, 3)
    save_and_close(fig, pdf)


def slide_timing(pdf):
    """Slide 4: Why now."""
    fig, ax = new_slide()

    section_label(ax, 0.6, 8.55, 'WHY NOW')

    ax.text(0.6, 7.85,
            'Three forces just collided.\nFirst mover owns the decade.',
            color=INK, fontsize=34, fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.22)

    # Small Meza sphere top-right (standardised)
    meza_sphere(ax, 14.9, 8.00, 0.55, alpha=0.85, gaze=SLIDE_GAZE[3])

    forces = [
        (EMBER,   '01',  'Voice AI is ready',
         'Consumer voice adoption +140% in 2 yrs.\n'
         'People speak to devices without friction.\n'
         'The habit is formed — the product has not arrived.'),
        (CORAL,   '02',  'LLMs truly understand',
         'Not autocomplete — real context, sentiment,\n'
         'relationship mapping across thousands of threads.\n'
         'Models hold a person\'s entire history now.'),
        (GOLD,    '03',  'Users have hit the wall',
         'Inbox zero is dead. People are desperate.\n'
         '74% cite email as their biggest source\n'
         'of daily work anxiety. They will switch.'),
    ]

    card_w = 4.35
    card_h = 4.4
    xs = [0.45, 5.1, 9.75]
    y0 = 1.0

    for i, (accent, num, title, body) in enumerate(forces):
        x0 = xs[i]
        card(ax, x0, y0, card_w, card_h, SURFACE, zorder=8)
        ax.add_patch(patches.Rectangle((x0, y0), 0.065, card_h,
                                        color=accent, zorder=9))
        ax.text(x0 + 0.30, y0 + card_h - 0.35, num,
                color=accent, fontsize=10, fontweight='bold',
                fontfamily='monospace', ha='left', va='top', zorder=20)
        ax.text(x0 + 0.30, y0 + card_h - 0.80, title,
                color=INK, fontsize=16, fontweight='bold',
                fontfamily='sans-serif', ha='left', va='top', zorder=20)
        ember_line(ax, x0 + 0.30, y0 + card_h - 1.20, card_w - 0.60,
                   lw=0.032, color=accent)
        ax.text(x0 + 0.30, y0 + card_h - 1.50, body,
                color=MUTED, fontsize=11, fontfamily='sans-serif',
                ha='left', va='top', zorder=20, linespacing=1.55)

    ax.text(W/2, 0.55,
            'The AI-native email category is unclaimed. First credible product owns a decade.',
            color=SUBTLE, fontsize=11, fontfamily='sans-serif',
            ha='center', va='bottom', zorder=20, style='italic')

    slide_number(ax, 4)
    save_and_close(fig, pdf)


def slide_meet_meza(pdf):
    """Slide 5: Meet Meza."""
    fig, ax = new_slide()

    section_label(ax, 0.6, 8.55, 'MEET MEZA')

    # Left column — sphere + identity
    meza_sphere(ax, 2.55, 5.3, 1.75, gaze=SLIDE_GAZE[4], smile_intensity=0.55)
    ax.text(2.55, 3.15, 'Meza', color=EMBER, fontsize=22, fontweight='bold',
            fontfamily='sans-serif', ha='center', va='top', zorder=20)
    ax.text(2.55, 2.68, "Your email's first real ally.",
            color=MUTED, fontsize=11.5, fontfamily='sans-serif',
            ha='center', va='top', zorder=20)
    # Trait line (single compact row)
    traits = ['Remembers', 'Speaks your tone', 'Always ready']
    for j, trait in enumerate(traits):
        ax.text(2.55, 2.15 - j * 0.38, trait,
                color=SUBTLE, fontsize=10,
                fontfamily='sans-serif', ha='center', va='top',
                zorder=20, style='italic')

    # Right column — dialogue
    rx   = 5.35
    rmax = W - 0.4
    ax.text(rx, 8.15, 'A morning, with Meza.',
            color=INK, fontsize=24, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='top', zorder=20)

    bubbles = [
        ('user',  ['"What needs my attention today?"']),
        ('meza',  [
            "Sarah from Stripe replied -- she's open to Thursday.",
            "You haven't spoken to James in 6 weeks.",
            "Want me to draft something warm for both?"
        ]),
        ('user',  ['"Yes -- and accept Thursday with Sarah."']),
        ('meza',  [
            "Done. Sarah's reply is sent.",
            "Draft to James is ready whenever you are.",
            "Anything else before you start your day?"
        ]),
    ]

    # Compute heights based on lines; lay out top-down
    y_b = 7.35
    line_h = 0.38
    bubble_pad_top = 0.35
    bubble_pad_bot = 0.25
    gap = 0.22
    for role, lines in bubbles:
        is_user = role == 'user'
        bg   = RAISED   if is_user else SURFACE
        border = SUBTLE if is_user else EMBER
        bx   = rx + 0.5 if is_user else rx
        bw   = rmax - bx
        lh   = bubble_pad_top + len(lines) * line_h + bubble_pad_bot
        card(ax, bx, y_b - lh, bw, lh, bg, radius=0.16,
             zorder=8, border_color=border, border_lw=0.8)
        if not is_user:
            ax.text(bx + 0.25, y_b - 0.12, 'Meza',
                    color=EMBER, fontsize=8, fontweight='bold',
                    fontfamily='sans-serif', ha='left', va='top', zorder=21)
        for li, line in enumerate(lines):
            ax.text(bx + 0.30, y_b - bubble_pad_top - li*line_h - 0.02,
                    line, color=INK, fontsize=11,
                    fontfamily='sans-serif', ha='left', va='top', zorder=20)
        y_b -= lh + gap

    # Kicker — clears dialogue
    ax.text(rx, 0.55,
            'No taps. No typing. No friction.  Email — working the way it always should have.',
            color=MUTED, fontsize=11.5, fontfamily='sans-serif',
            ha='left', va='bottom', zorder=20, style='italic')

    slide_number(ax, 5)
    save_and_close(fig, pdf)


def slide_product(pdf):
    """Slide 6: Three pillars with proper geometric icons."""
    fig, ax = new_slide()

    section_label(ax, 0.6, 8.55, 'THE PRODUCT')

    ax.text(0.6, 7.85, 'One surface.  Three superpowers.',
            color=INK, fontsize=34, fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.18)

    # Small Meza top-right, clear of the headline
    meza_sphere(ax, 14.9, 8.00, 0.55, alpha=0.85, gaze=SLIDE_GAZE[5])

    pillars = [
        (EMBER,  'memory',  'Relationship Memory',
         'Meza builds a living model of every person\n'
         'you\'ve ever emailed — their history, tone,\n'
         'and what they mean to you.\n\n'
         'The longer you use it, the smarter it gets.'),
        (CORAL,  'voice',   'Voice Done Right',
         'Hold the mic. Say what you mean.\n'
         'Meza writes the email in your voice,\n'
         'with the right context, ready to send.\n\n'
         'No prompt engineering. No copy-paste.'),
        (GOLD,   'bell',    'Proactive Outreach',
         'Meza notices when you\'ve gone quiet\n'
         'with someone who matters and surfaces\n'
         'a warm draft — before you realise\n'
         'you\'ve drifted.\n\n'
         'Relationships, kept.'),
    ]

    card_w = 4.35
    card_h = 5.3
    xs = [0.45, 5.1, 9.75]
    y0 = 0.95

    for i, (accent, icon_type, title, body) in enumerate(pillars):
        x0 = xs[i]
        card(ax, x0, y0, card_w, card_h, SURFACE, zorder=8)
        ax.add_patch(patches.Rectangle((x0, y0 + card_h - 0.07),
                                        card_w, 0.07, color=accent, zorder=9))

        # Icon circle
        icx = x0 + 0.85
        icy = y0 + card_h - 0.90
        ax.add_patch(Circle((icx, icy), 0.52, color=RAISED, zorder=9))

        if icon_type == 'memory':
            icon_memory(ax, icx, icy, 0.33, color=accent, zorder=15)
        elif icon_type == 'voice':
            icon_voice(ax, icx, icy, 0.38, color=accent, zorder=15)
        elif icon_type == 'bell':
            icon_proactive(ax, icx, icy, 0.33, color=accent, zorder=15)

        ax.text(x0 + 0.28, y0 + card_h - 1.70, title,
                color=INK, fontsize=15, fontweight='bold',
                fontfamily='sans-serif', ha='left', va='top', zorder=20)
        ember_line(ax, x0 + 0.28, y0 + card_h - 2.08,
                   card_w - 0.56, lw=0.032, color=accent)
        ax.text(x0 + 0.28, y0 + card_h - 2.35, body,
                color=MUTED, fontsize=10.8, fontfamily='sans-serif',
                ha='left', va='top', zorder=20, linespacing=1.55)

    slide_number(ax, 6)
    save_and_close(fig, pdf)


def slide_traction(pdf):
    """Slide 7: Track record — we've done the hard thing before."""
    fig, ax = new_slide()

    section_label(ax, 0.6, 8.55, 'OUR TRACK RECORD')

    ax.text(0.6, 7.85, "We've shipped the hard\nproblems before.",
            color=INK, fontsize=34, fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.2)

    # Meza sphere top-right — proud gaze, watching its own lineage below
    meza_sphere(ax, 14.9, 8.00, 0.55, alpha=0.85, gaze=SLIDE_GAZE[6])

    # ── Left column: two achievement cards ──
    col_w = 5.55

    # Card 1: Fraudsniper
    card1_h = 2.65
    card1_y = 3.65
    card(ax, 0.45, card1_y, col_w, card1_h, SURFACE, zorder=8)
    ax.add_patch(patches.Rectangle((0.45, card1_y + card1_h - 0.07),
                                    col_w, 0.07, color=EMBER, zorder=9))
    ax.text(0.80, card1_y + card1_h - 0.38, 'F R A U D S N I P E R',
            color=EMBER, fontsize=9.5, fontweight='bold',
            fontfamily='monospace', ha='left', va='top', zorder=20)
    ax.text(0.80, card1_y + card1_h - 0.95, '5B+',
            color=EMBER, fontsize=40, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='top', zorder=20)
    ax.text(2.90, card1_y + card1_h - 1.05, 'transactions processed',
            color=INK, fontsize=13, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='top', zorder=20)
    ax.text(2.90, card1_y + card1_h - 1.48, 'Cybersecurity FMS for banks.',
            color=MUTED, fontsize=10.5, fontfamily='sans-serif',
            ha='left', va='top', zorder=20)
    ember_line(ax, 0.80, card1_y + 0.70, col_w - 0.70, lw=0.022, color=SUBTLE)
    ax.text(0.80, card1_y + 0.50,
            'Battle-tested at banking scale — compliance-grade.',
            color=SUBTLE, fontsize=10, fontfamily='sans-serif',
            ha='left', va='top', zorder=20, style='italic')

    # Card 2: Venmail
    card2_h = 2.65
    card2_y = 0.85
    card(ax, 0.45, card2_y, col_w, card2_h, SURFACE, zorder=8)
    ax.add_patch(patches.Rectangle((0.45, card2_y + card2_h - 0.07),
                                    col_w, 0.07, color=CORAL, zorder=9))
    ax.text(0.80, card2_y + card2_h - 0.38, 'V E N M A I L',
            color=CORAL, fontsize=9.5, fontweight='bold',
            fontfamily='monospace', ha='left', va='top', zorder=20)
    ax.text(0.80, card2_y + card2_h - 0.95, '6M+',
            color=CORAL, fontsize=40, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='top', zorder=20)
    ax.text(2.90, card2_y + card2_h - 1.00, 'emails processed',
            color=INK, fontsize=13, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='top', zorder=20)
    ax.text(2.90, card2_y + card2_h - 1.42, '7,000+ signups.',
            color=MUTED, fontsize=10.5, fontfamily='sans-serif',
            ha='left', va='top', zorder=20)
    ember_line(ax, 0.80, card2_y + 0.70, col_w - 0.70, lw=0.022, color=SUBTLE)
    ax.text(0.80, card2_y + 0.50,
            'Where the Mezaam insight was born.',
            color=SUBTLE, fontsize=10, fontfamily='sans-serif',
            ha='left', va='top', zorder=20, style='italic')

    # ── Right column: origin-story + founders ──
    right_x = 6.50
    right_w = W - right_x - 0.45
    right_y = 0.85
    right_h = 6.50
    card(ax, right_x, right_y, right_w, right_h, SURFACE, zorder=8)
    ax.add_patch(patches.Rectangle((right_x, right_y + right_h - 0.07),
                                    right_w, 0.07, color=GOLD, zorder=9))

    ax.text(right_x + right_w/2, right_y + right_h - 0.55,
            'While building Venmail,\nwe realized:',
            color=INK, fontsize=19, fontweight='bold',
            fontfamily='sans-serif', ha='center', va='top',
            zorder=20, linespacing=1.25)
    ember_line(ax, right_x + 0.7, right_y + right_h - 1.75,
               right_w - 1.4, lw=0.035, color=GOLD)

    ax.text(right_x + 0.7, right_y + right_h - 2.15,
            "People don't need another AI tool.",
            color=INK, fontsize=14, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='top', zorder=20)
    ax.text(right_x + 0.7, right_y + right_h - 2.65,
            "They need an assistant that can\ntruly manage their emails.",
            color=MUTED, fontsize=12.5, fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.55)

    ax.text(right_x + 0.7, right_y + right_h - 3.95,
            "We're building it because we have the\n"
            "skills and experience to do so.",
            color=EMBER, fontsize=12.5, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='top',
            zorder=20, linespacing=1.55, style='italic')
    ax.text(right_x + 0.7, right_y + right_h - 4.95,
            "AI  ·  Cybersecurity  ·  Communication",
            color=GOLD, fontsize=10.5, fontweight='bold',
            fontfamily='monospace', ha='left', va='top', zorder=20)

    # ── Subtle Meza cue: genealogy trail ──
    # A tiny living line showing Fraudsniper → Venmail → Mezaam.
    trail_y = right_y + 1.25
    trail_x0 = right_x + 0.9
    trail_x1 = right_x + right_w - 0.9
    # Line
    ax.plot([trail_x0, trail_x1], [trail_y, trail_y],
            color=SUBTLE, lw=1.2, alpha=0.7, zorder=19)
    # Three checkpoint dots (Fraudsniper, Venmail, Mezaam)
    stops = [
        (trail_x0,                                   EMBER, 'Fraudsniper'),
        ((trail_x0 + trail_x1) / 2,                  CORAL, 'Venmail'),
        (trail_x1,                                   GOLD,  'Mezaam'),
    ]
    for i, (sx, sc, lbl) in enumerate(stops):
        # The last dot is a miniature Meza sphere — a literal hidden cue.
        if i == 2:
            meza_sphere(ax, sx, trail_y, 0.11, alpha=0.95,
                        zorder=20, gaze=(-0.3, 0.0), smile_intensity=0.6)
        else:
            ax.add_patch(Circle((sx, trail_y), 0.10,
                                 color=sc, zorder=20))
        ax.text(sx, trail_y - 0.32, lbl,
                color=MUTED if i < 2 else GOLD,
                fontsize=8.5,
                fontweight='bold' if i == 2 else 'normal',
                fontfamily='sans-serif',
                ha='center', va='top', zorder=20)

    # Founders line, compact (no separator — trail serves as visual divider)
    ax.text(right_x + 0.7, right_y + 0.75,
            'C. Opata — CEO · cybersecurity (12+ yrs)\n'
            'Seigha Filatei — CTO · ex-Microsoft / GitHub (10+ yrs)\n'
            'Stephen Muriuki — COO · partnerships (8+ yrs)',
            color=MUTED, fontsize=9.2, fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.55)

    slide_number(ax, 7)
    save_and_close(fig, pdf)


def slide_business(pdf):
    """Slide 8: Business."""
    fig, ax = new_slide()

    section_label(ax, 0.6, 8.55, 'THE BUSINESS')

    ax.text(0.6, 7.85, 'Simple SaaS.  Viral bottom-up.\nEnterprise expansion.',
            color=INK, fontsize=30, fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.22)

    # Meza sphere top-right
    meza_sphere(ax, 14.9, 8.00, 0.55, alpha=0.85, gaze=SLIDE_GAZE[7])

    # Unit economics strip — centered row above pricing
    metrics = [
        ('82%',   'Gross Margin'),
        ('8:1',   'LTV / CAC'),
        ('<6mo',  'Payback'),
        ('>120%', 'NRR Target'),
    ]
    # Place as a single strip centered in the space between headline and pricing
    strip_y = 5.55
    metric_spacing = 3.0
    metric_x_start = (W - (len(metrics)-1) * metric_spacing) / 2
    for i, (val, lbl) in enumerate(metrics):
        xi = metric_x_start + i * metric_spacing
        ax.text(xi, strip_y, val, color=GOLD, fontsize=22, fontweight='bold',
                fontfamily='sans-serif', ha='center', va='center', zorder=20)
        ax.text(xi, strip_y - 0.55, lbl, color=MUTED, fontsize=10,
                fontfamily='sans-serif', ha='center', va='center', zorder=20)
    ember_line(ax, 1.2, strip_y - 1.05, W - 2.4, lw=0.03, color=SUBTLE)

    # Pricing tiers
    tiers = [
        ('Free',   '$0',  '/mo',
         ['50 AI actions / month', 'Voice commands',
          'Morning briefing', '1 inbox'],
         SURFACE, MUTED, 'Growth engine'),
        ('Pro',    '$19', '/mo',
         ['Unlimited AI actions', 'Relationship memory',
          'Voice compose + send', '3 inboxes + calendar'],
         RAISED, EMBER, 'Most loved'),
        ('Teams',  '$15', '/seat/mo',
         ['All Pro features', 'Shared AI workflows',
          'Team relationship graph', 'SSO + admin controls'],
         SURFACE, GOLD, 'Enterprise land'),
    ]

    card_w = 4.35
    card_h = 3.9
    xs = [0.45, 5.1, 9.75]
    y0 = 0.45

    for i, (name, price, period, features, bg, accent, badge) in enumerate(tiers):
        x0 = xs[i]
        card(ax, x0, y0, card_w, card_h, bg, zorder=8)
        ax.add_patch(patches.Rectangle((x0, y0 + card_h - 0.065),
                                        card_w, 0.065, color=accent, zorder=9))

        ax.text(x0 + card_w - 0.22, y0 + card_h - 0.35, badge,
                color=accent, fontsize=8.5, fontweight='bold',
                fontfamily='sans-serif', ha='right', va='top', zorder=20)
        ax.text(x0 + 0.28, y0 + card_h - 0.70, name,
                color=INK, fontsize=17, fontweight='bold',
                fontfamily='sans-serif', ha='left', va='top', zorder=20)
        ax.text(x0 + 0.28, y0 + card_h - 1.20, price,
                color=accent, fontsize=26, fontweight='bold',
                fontfamily='sans-serif', ha='left', va='top', zorder=20)
        ax.text(x0 + 0.28 + len(price)*0.20 + 0.08, y0 + card_h - 1.50,
                period, color=MUTED, fontsize=10,
                fontfamily='sans-serif', ha='left', va='top', zorder=20)
        ember_line(ax, x0 + 0.28, y0 + card_h - 1.72,
                   card_w - 0.56, lw=0.028, color=SUBTLE)

        for j, feat in enumerate(features):
            bullet(ax, x0 + 0.28, y0 + card_h - 2.05 - j*0.42,
                   feat, color=MUTED, size=10, accent=accent)

    slide_number(ax, 8)
    save_and_close(fig, pdf)


def slide_market(pdf):
    """Slide 9: Market."""
    fig, ax = new_slide()

    section_label(ax, 0.6, 8.55, 'THE MARKET')

    ax.text(0.6, 7.85, 'A massive market.\nNo clear AI winner.\nYet.',
            color=INK, fontsize=38, fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.18)

    # Concentric rings — moved left to give labels clear room on the right
    cx, cy = 10.0, 4.4
    ring_data = [
        (2.80, SUBTLE,  '$620B', 'TAM — AI Productivity Software, 2030'),
        (1.80, MUTED,   '$52B',  'SAM — Email Clients + AI Assistants'),
        (0.95, EMBER,   '$4.2B', 'SOM — Premium AI Mail, 3 yr'),
    ]
    for r, color, _, _ in ring_data:
        ax.add_patch(Circle((cx, cy), r, facecolor='none',
                             edgecolor=color, linewidth=2.2, zorder=8))

    # Labels stacked vertically to the right of the rings (no overlap, no clip)
    label_x = cx + 3.05
    label_y = cy + 1.5
    for i, (r, color, label, sub) in enumerate(ring_data):
        ly = label_y - i * 1.20
        ax.text(label_x, ly, label,
                color=GOLD if color == EMBER else INK,
                fontsize=17 - i*2, fontweight='bold',
                fontfamily='sans-serif', ha='left', va='center', zorder=20)
        ax.text(label_x, ly - 0.42, sub, color=MUTED, fontsize=9.2,
                fontfamily='sans-serif', ha='left', va='center', zorder=20)

    # Meza sphere at centre of rings (smaller so glow doesn't wash ring 2)
    meza_sphere(ax, cx, cy, 0.55, zorder=10, gaze=SLIDE_GAZE[8],
                smile_intensity=0.5)

    # Left column tailwinds
    ax.text(0.6, 5.1, 'Key tailwinds', color=EMBER, fontsize=12,
            fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20)
    ember_line(ax, 0.6, 4.75, 5.2, lw=0.04)

    tailwinds = [
        '4.6B email users globally, +3% YoY',
        'Voice AI adoption +140% in 2 years',
        '$1.8T/yr lost to email inefficiency',
        'No dominant AI-native client exists',
        'First credible product owns the decade',
    ]
    for i, t in enumerate(tailwinds):
        bullet(ax, 0.60, 4.40 - i * 0.58, t, color=MUTED, size=11.5)

    slide_number(ax, 9)
    save_and_close(fig, pdf)


def slide_ask(pdf):
    """Slide 10: The ask."""
    fig, ax = new_slide()

    # Meza sphere — right side, smaller so glow stays clear of left column
    meza_sphere(ax, 13.8, 5.0, 1.6, gaze=SLIDE_GAZE[9], smile_intensity=0.65)

    # Small closing tagline under the sphere — feels intentional, not empty
    ax.text(13.8, 2.9, 'With you,',
            color=MUTED, fontsize=12, fontfamily='sans-serif',
            ha='center', va='top', zorder=20, style='italic')
    ax.text(13.8, 2.45, 'every day.',
            color=EMBER, fontsize=14, fontweight='bold',
            fontfamily='sans-serif', ha='center', va='top',
            style='italic', zorder=20)

    # ── Subtle cue: three ember pulses beneath "every day"
    # Echo of the Fraudsniper → Venmail → Mezaam lineage dots from slide 7.
    # Only those who saw the trail recognise it. Continuity, quietly signed.
    for i, (dx, sc, r) in enumerate([
        (-0.40, EMBER, 0.045),
        ( 0.00, CORAL, 0.045),
        ( 0.40, GOLD,  0.055),
    ]):
        ax.add_patch(Circle((13.8 + dx, 2.00), r,
                             color=sc, alpha=0.85, zorder=20))

    section_label(ax, 0.6, 8.55, 'THE INVITATION')

    ax.text(0.6, 7.85, '$1M Pre-Seed.',
            color=GOLD, fontsize=54, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='top', zorder=20)

    ax.text(0.6, 6.75,
            'Help Meza become the first thing\n'
            'the world wakes up to — not WhatsApp.',
            color=INK, fontsize=21, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='top',
            zorder=20, linespacing=1.3)

    ember_line(ax, 0.6, 6.05, 7.5)

    # Use of funds
    funds = [
        ('50%  ·  $500K', 'Product & Engineering'),
        ('25%  ·  $250K', 'AI Research & Relationship Modelling'),
        ('15%  ·  $150K', 'Growth & Community'),
        ('10%  ·  $100K', 'Infrastructure & Ops'),
    ]
    ax.text(0.6, 5.80, 'Use of funds', color=EMBER, fontsize=11,
            fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20)
    for i, (pct, label) in enumerate(funds):
        ax.text(0.6, 5.35 - i * 0.45, f'{pct}  —  {label}',
                color=MUTED, fontsize=11.5, fontfamily='sans-serif',
                ha='left', va='top', zorder=20)

    ember_line(ax, 0.6, 3.45, 7.5, lw=0.035, color=SUBTLE)

    # Milestones — compact row
    milestones = [
        (GOLD,   '50K',   'active users'),
        (EMBER,  '$750K', 'ARR'),
        (CORAL,  'V2.0',  'platform'),
        (EMERALD,'5+',    'enterprise pilots'),
    ]
    ax.text(0.6, 3.25, '12-month milestones', color=EMBER, fontsize=11,
            fontweight='bold', fontfamily='sans-serif',
            ha='left', va='top', zorder=20)
    milestone_spacing = 1.95
    for i, (accent, num, lbl) in enumerate(milestones):
        xi = 0.60 + i * milestone_spacing
        ax.text(xi, 2.80, num, color=accent, fontsize=20, fontweight='bold',
                fontfamily='sans-serif', ha='left', va='top', zorder=20)
        ax.text(xi, 2.35, lbl, color=MUTED, fontsize=9.5,
                fontfamily='sans-serif', ha='left', va='top', zorder=20)

    # Closing servant voice — contained to left column
    ax.text(0.6, 1.75,
            'Meza is a servant with a memory — humble, dedicated, always present.\n'
            'We seek partners who believe AI, done with care,\n'
            'can change how the world stays connected.',
            color=MUTED, fontsize=11.5, fontfamily='sans-serif',
            ha='left', va='top', zorder=20, linespacing=1.65, style='italic')

    ax.text(0.6, 0.55, 'meza.brainpad.me',
            color=EMBER, fontsize=14, fontweight='bold',
            fontfamily='sans-serif', ha='left', va='bottom', zorder=20)
    ax.text(W - 0.4, 0.55, 'c.opata@cloudspacetechs.com',
            color=SUBTLE, fontsize=10, fontfamily='sans-serif',
            ha='right', va='bottom', zorder=20)

    slide_number(ax, 10)
    save_and_close(fig, pdf)


# ══════════════════════════════════════════════════════════════════════════════
#  RENDER
# ══════════════════════════════════════════════════════════════════════════════

OUTPUT = r'C:\Users\Son\Downloads\mezaam_pitch.pdf'

with PdfPages(OUTPUT) as pdf:
    d = pdf.infodict()
    d['Title']   = 'Mezaam — Pre-Seed Round'
    d['Author']  = 'Mezaam / Brainpad'
    d['Subject'] = 'Pre-Seed Round Pitch — $1M'

    slide_cover(pdf)
    slide_truth(pdf)
    slide_numbers(pdf)
    slide_timing(pdf)
    slide_meet_meza(pdf)
    slide_product(pdf)
    slide_traction(pdf)
    slide_business(pdf)
    slide_market(pdf)
    slide_ask(pdf)

print('Done -> ' + OUTPUT)
print('Slides: 10 | Round: PRE-SEED $1M | Meza: alive across every slide')
