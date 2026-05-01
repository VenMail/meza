"""
Transform mezaam_a16z_pitch.pptx into a Meza-branded warm pitch deck.

Brand palette from the landing page:
  void    #0b0705   slide background
  surface #181110   card fills
  raised  #241e18   elevated cards
  ink     #f5ede0   primary text (cream, not white)
  muted   #9a8f82   secondary / captions
  subtle  #5a4e44   hints / disabled
  ember   #ff8a3d   Meza accent / CTA
  emerald #6fb091   positive / affirmed
  coral   #ff7b6b   warm highlight
  gold    #ffc94d   warmth / premium
"""

from pptx import Presentation
from pptx.util import Inches, Pt, Emu
from pptx.dml.color import RGBColor
from pptx.enum.text import PP_ALIGN
from pptx.oxml.ns import qn
from lxml import etree
import copy

# ── Brand palette ─────────────────────────────────────────────────────────────
VOID    = RGBColor(0x0b, 0x07, 0x05)
SURFACE = RGBColor(0x18, 0x11, 0x10)
RAISED  = RGBColor(0x24, 0x1e, 0x18)
INK     = RGBColor(0xf5, 0xed, 0xe0)
MUTED   = RGBColor(0x9a, 0x8f, 0x82)
SUBTLE  = RGBColor(0x5a, 0x4e, 0x44)
EMBER   = RGBColor(0xff, 0x8a, 0x3d)
EMERALD = RGBColor(0x6f, 0xb0, 0x91)
CORAL   = RGBColor(0xff, 0x7b, 0x6b)
GOLD    = RGBColor(0xff, 0xc9, 0x4d)

SW = Inches(10)
SH = Inches(5.625)

# ── New slide content — Meza voice ────────────────────────────────────────────
NEW_CONTENT = {
    0: {  # Cover
        "Text 62": ["Mezaam"],
        "Text 64": ["The email companion that remembers,\nso you never have to."],
        "Text 65": ["Relationship-first  \u00b7  Memory-native  \u00b7  Built for the people who matter"],
        "Text 67": [
            "Every email you have ever sent holds a map of everyone you love,",
            "everyone you work with, everyone you have been meaning to reach.",
            "We built Meza to be the first AI that truly honours that.",
        ],
        "Text 68": ["meza.brainpad.me"],
        "Text 69": ["Seed Round  \u00b7  a16z"],
    },
    1: {  # Problem
        "Text 0": ["Your inbox knows everything about your life.\nIt has never known you."],
        "Text 1": ["THE HONEST TRUTH"],
        "Text 3": ["28%"],
        "Text 4": ["of your day", "spent on email \u2014 not on the people behind it"],
        "Text 6": ["347B"],
        "Text 7": ["emails sent daily \u2014", "almost none handled with intelligence"],
        "Text 9": ["4hrs"],
        "Text 10": ["lost to inbox management", "every day, across 4.6 billion people"],
        "Text 11": ["Why this keeps happening:"],
        "Text 12": ["Email clients treat your inbox like a sorted list \u2014 not a map of your relationships"],
        "Text 13": ["No memory. No context. No care. Just an unread count that never stops climbing."],
        "Text 14": ["Voice-first email interaction simply does not exist at consumer grade \u2014 yet"],
    },
    2: {  # Solution
        "Text 1": ["HOW MEZA HELPS"],
        "Text 2": ["One companion.\nEvery inbox.\nEveryone who matters."],
        "Text 3": [
            "Meza is a voice-first AI companion that lives in your email,",
            "learns your relationships, and works quietly in the background \u2014",
            "so the people you care about never fall through the cracks.",
        ],
        "Text 6": ["Brief me every morning"],
        "Text 7": ["Your inbox, read aloud \u2014 people first, noise last"],
        "Text 10": ["Remembers everyone"],
        "Text 11": ["Meza builds a model of every connection: their history, tone, and what they mean to you"],
        "Text 14": ["Voice done right"],
        "Text 15": ["Say what you mean. Meza writes the email \u2014 in your voice, ready to send"],
        "Text 18": ["Reaches out for you"],
        "Text 19": ["Noticed you have been quiet with someone? Meza surfaces a ready draft \u2014 before you ask"],
        "Text 20": ['"Like having a brilliant EA who actually cares about your relationships \u2014'],
        "Text 22": ['not just your to-do list."'],
    },
    3: {  # Product Experience
        "Text 0": ["IN PRACTICE"],
        "Text 1": ["Quiet. Proactive.\nAlways there."],
        "Text 3": ["\U0001f3a4  Good morning, Meza\u2026"],
        "Text 5": ['"What needs my attention today?"'],
        "Text 7": [
            "Sarah from Stripe replied about the contract \u2014 she is open to Thursday.",
            "You have not spoken to James in 6 weeks. Want me to draft a note?",
        ],
        "Text 9": ['"Yes \u2014 and send the Stripe reply, agree to Thursday."'],
        "Text 11": ["\u2713 Done. Draft to James is ready whenever you are."],
        "Text 14": ["Voice-First Interface"],
        "Text 15": [
            "Speak naturally to your inbox. Meza understands commands,",
            "context, and intent \u2014 no taps, no typing, no friction.",
        ],
        "Text 18": ["Memory That Compounds"],
        "Text 19": [
            "Meza remembers every person, every thread, every tone.",
            "The longer you use it, the more it understands who matters.",
        ],
        "Text 22": ["Actions at Human Speed"],
        "Text 23": [
            "Summarise, reply, reach out, or archive \u2014 all from",
            "a single spoken word. Email the way it always should have been.",
        ],
    },
    4: {  # Market
        "Text 1": ["THE OPPORTUNITY"],
        "Text 2": ["4.6 billion email users.\nNo AI that truly serves them.\nThat is the opening."],
        "Text 5": ["TAM  \u00b7  AI Productivity Software"],
        "Text 6": ["$620B"],
        "Text 7": ["by 2030"],
        "Text 10": ["SAM  \u00b7  Email Clients + AI Assistants"],
        "Text 11": ["$52B"],
        "Text 12": ["addressable now"],
        "Text 15": ["SOM  \u00b7  Premium AI Mail Tools"],
        "Text 16": ["$4.2B"],
        "Text 17": ["within 3 years"],
        "Text 18": ["Why the window is open right now:"],
        "Text 19": ["\u2192  4.6B email users globally, growing 3% YoY \u2014 none served by an AI-native client"],
        "Text 20": ["\u2192  Voice AI adoption up 140% in 2 years  \u00b7  $1.8T/yr lost to email inefficiency"],
        "Text 21": ["\u2192  The dominant AI email category is unclaimed. We intend to own it."],
    },
    5: {  # Business Model
        "Text 0": ["HOW WE GROW"],
        "Text 1": ["Free to start.\nIndispensable to keep."],
        "Text 3": ["Free"],
        "Text 4": ["$0 / mo"],
        "Text 5": ["50 AI actions / month"],
        "Text 6": ["Voice commands"],
        "Text 7": ["Morning briefings"],
        "Text 8": ["1 connected inbox"],
        "Text 9": ["Our growth engine"],
        "Text 11": ["MOST LOVED"],
        "Text 12": ["Pro"],
        "Text 13": ["$19 / mo"],
        "Text 14": ["Unlimited AI actions"],
        "Text 15": ["Relationship memory"],
        "Text 16": ["Voice compose & send"],
        "Text 17": ["3 inboxes + calendar"],
        "Text 18": ["Core revenue"],
        "Text 20": ["Teams"],
        "Text 21": ["$15 / user / mo"],
        "Text 22": ["All Pro features"],
        "Text 23": ["Shared AI workflows"],
        "Text 24": ["Team relationship graph"],
        "Text 25": ["SSO + admin controls"],
        "Text 26": ["Enterprise land & expand"],
        "Text 28": ["LTV/CAC target: 8:1     |  Gross Margin: 82%     |  Payback: <6 months     |  NRR target: >120%"],
    },
    6: {  # Competitive Moat
        "Text 1": ["WHY MEZA"],
        "Text 2": ["We did not bolt AI onto email.\nWe started there."],
        "Text 4": ["Product"],
        "Text 6": ["Voice-First"],
        "Text 8": ["AI Core"],
        "Text 10": ["UX Paradigm"],
        "Text 12": ["Positioning"],
        "Text 14": ["Gmail / Outlook"],
        "Text 16": ["\u2717"],
        "Text 18": ["Partial"],
        "Text 20": ["Legacy"],
        "Text 22": ["Incumbents, not innovators"],
        "Text 24": ["Superhuman"],
        "Text 26": ["\u2717"],
        "Text 28": ["Limited"],
        "Text 30": ["Keyboard"],
        "Text 32": ["Speed, not intelligence"],
        "Text 34": ["Notion Mail / Hey"],
        "Text 36": ["\u2717"],
        "Text 38": ["Minimal"],
        "Text 40": ["Modern"],
        "Text 42": ["Opinionated, not memory-native"],
        "Text 44": ["Mezaam \u2726"],
        "Text 46": ["\u2713"],
        "Text 48": ["Full AI"],
        "Text 50": ["Voice-first"],
        "Text 52": ["Built to serve you, not sort you"],
        "Text 53": ["What keeps us ahead:"],
        "Text 54": ["Voice-first UX moat \u2014 interaction habit is hard to unlearn"],
        "Text 55": ["Relationship memory \u2014 deeper the use, stronger the model"],
        "Text 56": ["Data flywheel \u2014 every conversation makes Meza smarter"],
        "Text 57": ["Venmail infrastructure \u2014 our own sending and delivery layer"],
    },
    7: {  # GTM
        "Text 0": ["OUR PATH"],
        "Text 1": ["Word of mouth first.\nBottoms-up always."],
        "Text 6": ["Phase 1"],
        "Text 7": ["0 \u2013 6 Months"],
        "Text 8": ["Seed the believers"],
        "Text 9": ["Invite-only beta: 5K productivity-obsessed early adopters"],
        "Text 10": ["Product-led growth \u2014 every wow moment shares itself"],
        "Text 11": ["Influencer partnerships: founders, PMs, tech creators"],
        "Text 12": ["Phase 1"],
        "Text 16": ["Phase 2"],
        "Text 17": ["6 \u2013 18 Months"],
        "Text 18": ["Cross the chasm"],
        "Text 19": ["App Store launch with freemium flywheel"],
        "Text 20": ["SEO + content: own the AI email category"],
        "Text 21": ["B2B: land SMB teams through bottoms-up adoption"],
        "Text 22": ["Phase 2"],
        "Text 26": ["Phase 3"],
        "Text 27": ["18 \u2013 36 Months"],
        "Text 28": ["Platform moment"],
        "Text 29": ["Enterprise contracts + SSO rollouts"],
        "Text 30": ["Mezaam API \u2014 third-party relationship integrations"],
        "Text 31": ["Expand beyond email \u2192 full AI communications companion"],
        "Text 32": ["Phase 3"],
    },
    8: {  # Vision
        "Text 2": ["WHERE WE ARE GOING"],
        "Text 3": ["Email first.\nEvery relationship next."],
        "Text 4": [
            "Meza starts with the inbox \u2014 the richest, most personal dataset you own.",
            "But email is just the beginning of what it means to truly know someone.",
        ],
        "Text 6": ["\u2192"],
        "Text 8": ["Today"],
        "Text 9": ["AI Email Companion"],
        "Text 10": ["Morning briefings \u00b7 voice compose \u00b7 relationship memory"],
        "Text 12": ["\u2192"],
        "Text 14": ["Year 2"],
        "Text 15": ["AI Communications Hub"],
        "Text 16": ["Email + Slack + SMS + Calendar \u2014 one unified memory"],
        "Text 19": ["Year 3+"],
        "Text 20": ["AI Life Companion"],
        "Text 21": ["The personal assistant that was always promised \u2014 finally here"],
        "Text 22": [
            "\u201cThe people who matter to you deserve more than an unread count.",
            "Meza is how we give that back.\u201d",
        ],
    },
    9: {  # Ask
        "Text 2": ["JOIN US"],
        "Text 3": ["$3M Seed"],
        "Text 4": ["Help us make AI feel human for the first time."],
        "Text 5": ["Use of Funds:"],
        "Text 8": ["Product & Engineering"],
        "Text 9": ["50%  \u00b7  $1.5M"],
        "Text 12": ["AI Research & Relationship Modelling"],
        "Text 13": ["25%  \u00b7  $750K"],
        "Text 16": ["Growth & Community"],
        "Text 17": ["15%  \u00b7  $450K"],
        "Text 20": ["Infrastructure & Ops"],
        "Text 21": ["10%  \u00b7  $300K"],
        "Text 22": ["18-Month Milestones:"],
        "Text 24": ["100K"],
        "Text 25": ["Active Users"],
        "Text 27": ["$2M"],
        "Text 28": ["ARR"],
        "Text 30": ["V2.0"],
        "Text 31": ["Platform Launch"],
        "Text 33": ["10+"],
        "Text 34": ["Enterprise Pilots"],
        "Text 36": [
            "Meza is a servant with a memory \u2014 humble, dedicated, always present.",
            "We are looking for partners who believe that AI, done with care,",
            "can change how the world stays connected.",
        ],
        "Text 37": ["meza.brainpad.me"],
    },
}

# Section labels that should be ember colored
SECTION_LABELS = {
    "THE HONEST TRUTH", "HOW MEZA HELPS", "IN PRACTICE", "THE OPPORTUNITY",
    "HOW WE GROW", "WHY MEZA", "OUR PATH", "WHERE WE ARE GOING", "JOIN US",
    "PRODUCT EXPERIENCE", "THE PROBLEM", "THE SOLUTION", "MARKET OPPORTUNITY",
    "BUSINESS MODEL", "COMPETITIVE MOAT", "GO-TO-MARKET", "THE VISION", "THE ASK",
}

GOLD_TEXTS = {
    "28%", "347B", "4hrs", "$620B", "$52B", "$4.2B",
    "$3M Seed", "$3M", "100K", "$2M", "V2.0", "10+",
    "$0 / mo", "$19 / mo", "$15 / user / mo",
    "$0/mo", "$19/mo", "$15/user/mo",
}


def set_slide_bg(slide, color: RGBColor):
    bg = slide.background
    fill = bg.fill
    fill.solid()
    fill.fore_color.rgb = color


def color_all_runs(tf, color: RGBColor):
    for para in tf.paragraphs:
        for run in para.runs:
            run.font.color.rgb = color


def replace_tf_text(tf, lines, color=None, bold=None, font_size=None):
    """Replace all paragraphs in a text frame with new lines."""
    if color is None:
        color = INK
    txBody = tf._txBody

    # Get template paragraph (copy its properties)
    existing = txBody.findall(qn('a:p'))
    tmpl = copy.deepcopy(existing[0]) if existing else None

    # Remove all paragraphs
    for p in existing:
        txBody.remove(p)

    def make_paragraph(text, tmpl_p):
        if tmpl_p is not None:
            new_p = copy.deepcopy(tmpl_p)
        else:
            new_p = etree.Element(qn('a:p'))

        # Clear runs and breaks
        for child in list(new_p):
            tag = child.tag
            if tag in (qn('a:r'), qn('a:br')):
                new_p.remove(child)

        # Build run
        r = etree.SubElement(new_p, qn('a:r'))
        rPr_attrib = {'lang': 'en-GB', 'dirty': '0'}
        if font_size:
            rPr_attrib['sz'] = str(int(font_size * 100))
        if bold is not None:
            rPr_attrib['b'] = '1' if bold else '0'
        rPr = etree.SubElement(r, qn('a:rPr'), attrib=rPr_attrib)

        # Color
        sf = etree.SubElement(rPr, qn('a:solidFill'))
        etree.SubElement(sf, qn('a:srgbClr'), attrib={'val': f'{color[0]:02X}{color[1]:02X}{color[2]:02X}'})

        t = etree.SubElement(r, qn('a:t'))
        t.text = text
        return new_p

    for line in lines:
        txBody.append(make_paragraph(line, tmpl))


def add_gradient_sphere(slide, left, top, size):
    """Add a coral→ember→gold gradient ellipse to represent Meza."""
    shape = slide.shapes.add_shape(9, left, top, size, size)  # 9 = ellipse
    shape.line.fill.background()

    sp = shape._element
    spPr = sp.find(qn('p:spPr'))

    # Remove default fill
    for tag in (qn('a:solidFill'), qn('a:gradFill'), qn('a:noFill'), qn('a:pattFill')):
        for el in spPr.findall(tag):
            spPr.remove(el)

    grad_xml = (
        '<a:gradFill xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">'
        '<a:gsLst>'
        '<a:gs pos="0"><a:srgbClr val="FF7B6B"/></a:gs>'
        '<a:gs pos="50000"><a:srgbClr val="FF8A3D"/></a:gs>'
        '<a:gs pos="100000"><a:srgbClr val="FFC94D"/></a:gs>'
        '</a:gsLst>'
        '<a:lin ang="5400000" scaled="0"/>'
        '</a:gradFill>'
    )
    spPr.insert(0, etree.fromstring(grad_xml))

    # Soft glow
    effect_xml = (
        '<a:effectLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">'
        '<a:outerShdw blurRad="800000" dist="0" dir="0" algn="ctr" rotWithShape="0">'
        '<a:srgbClr val="FF8A3D"><a:alpha val="28000"/></a:srgbClr>'
        '</a:outerShdw>'
        '</a:effectLst>'
    )
    if spPr.find(qn('a:effectLst')) is None:
        spPr.append(etree.fromstring(effect_xml))


def add_ember_stripe(slide):
    """Thin ember line across the top of every slide."""
    s = slide.shapes.add_shape(1, 0, 0, SW, Emu(55000))
    s.fill.solid()
    s.fill.fore_color.rgb = EMBER
    s.line.fill.background()


def add_ember_dot(slide, left, top, size=Emu(90000)):
    """Small ember circle accent."""
    s = slide.shapes.add_shape(9, left, top, size, size)
    s.fill.solid()
    s.fill.fore_color.rgb = EMBER
    s.line.fill.background()


def transform(input_path, output_path):
    prs = Presentation(input_path)

    for idx, slide in enumerate(prs.slides):
        # ── 1. Dark void background ───────────────────────────────────────────
        set_slide_bg(slide, VOID)

        # ── 2. Ember stripe at top ────────────────────────────────────────────
        add_ember_stripe(slide)

        # ── 3. Update text content + colors ──────────────────────────────────
        content = NEW_CONTENT.get(idx, {})

        for shape in slide.shapes:
            if not shape.has_text_frame:
                continue
            tf = shape.text_frame
            name = shape.name
            raw  = ' '.join(p.text for p in tf.paragraphs).strip()

            if name in content:
                lines = content[name]
                joined = ' '.join(lines)

                if raw in SECTION_LABELS or joined in SECTION_LABELS:
                    replace_tf_text(tf, lines, EMBER, bold=True, font_size=8)
                elif raw in GOLD_TEXTS or joined in GOLD_TEXTS:
                    replace_tf_text(tf, lines, GOLD, bold=True)
                elif name in ("Text 62",):  # "Mezaam" brand name
                    replace_tf_text(tf, lines, EMBER, bold=True)
                elif name in ("Text 44",):  # "Mezaam ✦" in competitor table
                    replace_tf_text(tf, lines, EMBER, bold=True)
                elif raw in ("✓", "\u2713"):
                    replace_tf_text(tf, lines, EMERALD, bold=True)
                elif raw in ("✗", "\u2717"):
                    replace_tf_text(tf, lines, SUBTLE)
                elif "brainpad.me" in raw:
                    replace_tf_text(tf, lines, EMBER)
                else:
                    replace_tf_text(tf, lines, INK)
            else:
                # Shapes not in new content map: just recolor
                color_all_runs(tf, MUTED)

        # ── 4. Post-pass: semantic color overrides ────────────────────────────
        for shape in slide.shapes:
            if not shape.has_text_frame:
                continue
            tf  = shape.text_frame
            raw = ' '.join(p.text for p in tf.paragraphs).strip()

            if raw in SECTION_LABELS:
                color_all_runs(tf, EMBER)
            elif raw in GOLD_TEXTS:
                color_all_runs(tf, GOLD)
            elif raw in ("\u2713", "✓"):
                color_all_runs(tf, EMERALD)
            elif raw in ("\u2717", "✗"):
                color_all_runs(tf, SUBTLE)
            elif "brainpad.me" in raw:
                color_all_runs(tf, EMBER)
            elif raw in ("Seed Round  \u00b7  a16z", "Seed Round · a16z"):
                color_all_runs(tf, MUTED)
            elif raw in ("MOST LOVED", "MOST POPULAR"):
                color_all_runs(tf, GOLD)

        # ── 5. Meza character sphere ──────────────────────────────────────────
        sz = Inches(1.0)
        if idx == 0:   # Cover — upper right
            add_gradient_sphere(slide, SW - Inches(1.35), Inches(0.35), sz)
        elif idx == 8: # Vision — lower left
            add_gradient_sphere(slide, Inches(0.25), SH - Inches(1.45), sz)
        elif idx == 9: # Ask — lower right
            add_gradient_sphere(slide, SW - Inches(1.35), SH - Inches(1.45), sz)

        # Ember accent dots on section label slides
        if idx in (1, 2, 4, 5, 6, 7):
            add_ember_dot(slide, Inches(0.25), Inches(0.22), Emu(80000))

    prs.save(output_path)
    print(f"Saved to: {output_path}")


if __name__ == "__main__":
    transform(
        r"C:\Users\Son\Downloads\mezaam_a16z_pitch.pptx",
        r"C:\Users\Son\Downloads\mezaam_a16z_pitch_meza.pptx",
    )
