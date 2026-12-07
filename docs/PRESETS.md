# Factory presets

AmpForge ships **155 factory presets** across 11 populated categories. They
are real, mix-ready starting points: each one is loudness-calibrated, uses a
specific amp/cab/mic combination and only the effects that the sound needs.

The same list is available in the plug-in's program menu and from the CLI:

```bash
ampforge presets
ampforge presets --category Metal
ampforge info "Recto Modern"
ampforge tone /tmp/recto.wav --preset "Recto Modern"
ampforge loudness --preset "Recto Modern"
ampforge check
```

## Loudness contract

Every factory preset is measured with the same BS.1770-style meter: K-weighting,
400 ms blocks with 100 ms hops, an absolute −70 LUFS gate and a −10 LU relative
gate, summed across both channels, plus a 4× oversampled true-peak estimate.
The calibration signal is the one-second Karplus–Strong pluck at MIDI 52 and
48 kHz. `ampforge check`, `ampforge loudness --preset` and the quality suite all
call the single `amp_core::preset_metrics::measure_preset` implementation at
the one documented contract block size, **512 samples**, so command, test and
documentation cannot drift into different render loops. (`ampforge loudness
--file` measures an arbitrary WAV directly with the same BS.1770 meter; it is
not a preset render.)

- **Target:** −14.0 LUFS integrated.
- **Standard window:** −15.5 … −12.5 LUFS (143 presets).
- **Peak ceiling:** 0.70 sample peak, with limiter gain reduction no deeper
  than the −4 dB guideline (0.05 dB measurement tolerance; the bank's current
  worst measurement is −4.0 dB).
- **Relative character:** clean and ambient sounds sit toward the lower edge of
  the window; crunch, rock, metal and lead sounds sit toward the upper edge, so
  a high-gain patch still reads forward without flattening the bank.

Twelve naturally dynamic patches are deliberate, documented exceptions. They
are declared in the preset data with `preset_quiet!`, so a new measurement
cannot silently drift: the reason lives next to the preset, not in a test
allow-list. These are reference readings on the fixed one-second, MIDI-52
calibration pluck; another note or playing dynamic will read differently,
which is why the window is the contract rather than one exact number.

| Quiet exception | Declared range (LUFS) | Measured | Why |
| --- | ---: | ---: | --- |
| Acoustic DI | -21.1..-19.5 | -20.3 LUFS | Naturally dynamic acoustic source; the pick transients need this headroom. |
| Dreadnought Air | -21.0..-19.4 | -20.2 LUFS | A close-miked dreadnought is intentionally dynamic; limiting it into the window would flatten the strum. |
| Fingerstyle Air | -20.3..-18.7 | -19.5 LUFS | Fingerstyle playing lives in the transients; the quieter setting is deliberate. |
| Nashville High-Strung | -19.9..-18.3 | -19.1 LUFS | Naturally dynamic acoustic source; the pick transients need this headroom. |
| Piezo Stage DI | -19.1..-17.5 | -18.3 LUFS | Naturally dynamic acoustic source; the pick transients need this headroom. |
| Flip-Top Bass | -18.6..-17.0 | -17.8 LUFS | Bass fundamental and transients need headroom; forcing this into the window would audibly pump the limiter. |
| Acoustic Ambient | -18.5..-16.9 | -17.7 LUFS | An ambient acoustic bed is meant to sit under the mix; raising it would crowd the guitar. |
| Upright Noir | -18.1..-16.5 | -17.3 LUFS | An upright bass is intentionally woody and dynamic; the quieter setting preserves the finger noise. |
| Bass DI Clean | -17.9..-16.3 | -17.1 LUFS | Bass fundamental and transients need headroom; forcing this into the window would audibly pump the limiter. |
| Bass Foundation | -17.6..-16.0 | -16.8 LUFS | Bass fundamental and transients need headroom; forcing this into the window would audibly pump the limiter. |
| Bass Chorus | -17.2..-15.6 | -16.4 LUFS | Bass fundamental and transients need headroom; forcing this into the window would audibly pump the limiter. |
| Piezo Warmth | -16.8..-15.6 | -16.0 LUFS | Naturally dynamic acoustic source; the pick transients need this headroom. |

The table is executable: `amp-core/tests/docs_contract.rs` parses it, compares
every name, declared range and exact reason with the preset data, and
re-measures each exception through the shared path to catch a stale reading.
It also checks the 143/12 standard/exception count in this document and the
README. Bass Synth Lead now uses a 50% tape stage to round its filter
transients and returns to the standard window at −15.3 LUFS, −1.1 dB limiter
reduction and 0.700 peak.

`ampforge check` prints each preset's LKFS, true peak, sample peak, RMS, crest
factor and the deepest limiter reduction over the whole render, then the
library spread and the exception count.
It exits non-zero when a preset leaves its declared range, exceeds the peak
ceiling or leans harder than the −4 dB limiter guideline.

## Categories

| Category | Presets | Focus |
| --- | ---: | --- |
| Clean | 24 | Sparkling, warm, DI, acoustic-adjacent and pedal-platform cleans |
| Crunch | 20 | Edge-of-breakup, Plexi, AC30, Dumble, indie and blues crunch |
| Rock | 22 | Classic and modern rock rhythm and lead tones |
| Metal | 20 | Thrash, death, djent, doom, metalcore and modern high gain |
| Funk | 7 | Envelope filters, auto-wah, octave doubles and tight rhythm machines |
| Country | 6 | Nashville snap, chicken pickin', pedal-steel cry and Bakersfield twang |
| Ambient | 24 | Post-rock, shoegaze, soundscapes, long delays and shimmer |
| Bass | 12 | DI, amp, drive, fuzz, chorus, dub and metal bass |
| Lead | 7 | Singing, delay-soaked solo voices from glassy to molten |
| Acoustic | 7 | Piezo, mic'd, fingerstyle, high-strung and stage acoustic |
| Experimental | 6 | Pitch, lo-fi, ring modulation and signal-turned textures |

The catalogue below is grouped by browser category. Presets from the creative and
signature banks are spread through the categories they suit; the browser order is
the factory program order.

## Clean (24)

- **Twin Clean** — Blackface sparkle with a wide, open top end — the reference clean tone.
- **Jazz Chorus** — Ultra-wide solid-state clean with a silky chorus and no grit at all.
- **Edge Of Clean** — Just on the edge: pick softly for clean, dig in for a little hair.
- **Pedal Platform** — Neutral, dynamic clean designed to take pedals without fighting them.
- **Vox Glow** — Top-boost chime with a soft treble sheen — glassy, jangly and warm.
- **Tweed Lantern** — Tweed warmth with a loose, woody low end and a soft midrange glow.
- **Deluxe Dusk** — A small blackface combo at dusk: warm, round and just slightly soft.
- **Hiwatt Air** — Huge, hi-fi British headroom: firm lows, honest mids and no compression.
- **Dumble Velvet** — Smooth, vocal ODS clean with a creamy midrange and a long, soft tail.
- **Nashville Snap** — Telecaster bite with a fast compressor and a tiny slapback — pure session.
- **Funk Envelope** — A quacky envelope filter over a tight clean — chicken scratch with grease.
- **Glass Horizon** — Wide, shimmering post-rock clean — chorus, dual delay and a long sky.
- **Studio Console** — Direct-to-console clean: FET compression, a hint of tape and no room.
- **Bass Foundation** — A deep, compressed bass clean that sits under a mix without mud.
- **Matchless Halo** — Class-A EL84 sparkle with a breath of vibrato and a wide alnico cab.
- **Skyline Clean** — Mark-series clean with a scooped mid and a polished, hi-fi top end.
- **Surf 1962** — Outboard spring, amp tremolo and a bright, splashy Dick Dale twang.
- **Warm Hollowbody** — Dark, woody jazz clean — rolled-off highs and a soft, round low end.
- **Rack Chorus** — Eighties studio rack clean: dimension chorus, digital delay and polish.
- **Prog Clean** — Wide, glassy clean with chorus and a hall that goes on forever.
- **Metalcore Clean** — Chorused, delayed and glassy; the calm before the drop.
- **Nu-Metal Clean** — Dark, detuned clean with a filtered delay and a wide auto-pan.
- **Lo-Fi Jazz** — A smoky Jazz Chorus through a warm, slightly broken sampler — late-night and close.
- **Warped Tape Ballad** — A warm Deluxe with failing tape wobble and a soft spring behind it — worn and intimate.

## Crunch (20)

- **Plexi Crunch** — A 100-watt stack turned up past the point of politeness.
- **AC30 Chime** — Top-boost jangle with the midrange bark of a hot AC30.
- **Bluesbreaker** — The Beano sound: guitar, cable, amp, and nothing else.
- **Tweed Breakup** — Fifty watts of tweed protest — loose lows, gritty mids, honest
- **Screamer Into Plexi** — Green pedal, hot amp: the sound of every rock record since 1979.
- **JTM Blues** — A JTM45 on ten with the guitar volume rolled back: sweet, vocal blues.
- **800 Rock** — The archetypal British rock roar: biting mids, firm lows, no fizz.
- **Ember Stack** — Orange-tinted crunch: thick, chewy and just dirty enough to snarl.
- **Dumble Lead** — Singing ODS lead tone: creamy sustain, articulate pick attack, long tail.
- **Matchless Roar** — Class-A grind with an alnico bark — half Vox, half bulldog.
- **SLO Bite** — Soldano crunch: glossy highs, tight lows and a lead-ready midrange.
- **Beast Bite** — Hot-rodded British crunch with a clean boost out front for extra teeth.
- **Beatle Jangle** — Compressed, bright and impossibly jangly — twelve strings welcome.
- **Indie Haze** — Wobbly chorus and a soft analog repeat behind a lazy AC15 crunch.
- **Southern Slide** — Greasy tweed crunch with a Screamer pushing it into slide territory.
- **Sugar Rush** — Pop-punk crunch: bright, fast and loud, with a distortion pedal on top.
- **Blues Driver** — A Deluxe on the edge with a transparent pedal giving it a gentle shove.
- **Modern Crunch** — JVM crunch: flexible, polished and ready for a stadium chorus.
- **Velvet Fuzz** — A civilised Big Muff into a dirty Orange — huge, fuzzy and warm.
- **Bright Knight** — A treble booster into a hot AC30: focused, regal and cutting.

## Rock (22)

- **JCM Roar** — Hot-rodded 800: crunchy rhythm, biting lead, unmistakable midrange.
- **Southern Rock** — Greasy slide tone with a touch of room and a lot of swagger.
- **Classic Stack** — Wide double-tracked rhythm: two amps, two cabs, one wall of sound.
- **Plexi Thunder** — A hundred watts of unapologetic crunch; the riff that levels a stadium.
- **Tweed Edge** — Saggy tweed breakup with a pedalboard's worth of grease under your fingers.
- **Chime Stack** — Bell-like top end and a jangle that cuts through any mix.
- **Brown Sound** — Variac-fed plexi fury: squawk, sustain and a phase swirl around every note.
- **Hair Metal Anthem** — Aqua-net and a stack of chorus: bright, wide and shamelessly 1987.
- **Punk Basement** — No pedals, no apologies, just a cranked 800 and a dripping ceiling.
- **Pop Punk Sparkle** — Palm-muted bounce with a bright, radio-ready sheen.
- **Grunge Mud** — A Twin drowned in fuzz, flannel and feedback.
- **Seattle Doom** — Down-tuned, tar-thick and slow enough to feel it in your chest.
- **Stoner Fuzz** — Warm germanium fuzz into a cooking JTM: hazy, heavy, hypnotic.
- **Sludge Wall** — Two ruined amps in parallel, one colossal wall of filth.
- **Desert Caravan** — Sun-bleached stoner groove with a spring tank trailing behind.
- **Surf Spy** — Tremolo-panned twang and a splashy spring tank; shake it, baby.
- **Rockabilly Slap** — Gretsch twang with tape slap and a snare-case room.
- **Shoegaze Haze** — A shimmering wall of fuzz, chorus and ping-pong haze.
- **Garage Trash** — One tiny combo, one broken fuzz, zero fidelity.
- **Arena Anthem** — Double-tracked British stacks, built for the last chorus.
- **Tape Worn Indie** — AC30 jangle run through worn tape: soft bits, wow and a springy room.
- **Detuned Double** — Plexi crunch with a detuned second guitar baked in — wide without double-tracking.

## Metal (20)

- **Recto Modern** — Scooped, saturated and enormous — the sound of a downtuned wall.
- **5150 Rhythm** — Brown-sound rhythm: tight lows, grinding mids, endless sustain.
- **Djent Tight** — No low-end mud, no fret noise: a surgical gate and a metallic top.
- **Swedish Chainsaw** — Buzzsaw HM-2 into a cranked stack, plus a second amp for width.
- **Thrash Bay Area** — Tight, scooped and palm-muted to a razor's edge; pure bay-area violence.
- **Teutonic Thrash** — German precision with a chainsaw in the midrange.
- **Death Metal Buzz** — HM-2 all the way up: a buzzing, saw-toothed wall of Swedish steel.
- **Melodeath Lead** — Harmonic-minor heroics with a galloping delay tail.
- **Modern Metalcore** — Gated, clicky and huge: the sound of a breakdown landing.
- **Nu-Metal Bounce** — Scooped, bouncy and mean; a seven-string strut with attitude.
- **Doom Mammoth** — A woolly mammoth of fuzz shaking a 4x12 until the floor moves.
- **Funeral Sludge** — Tone Bender dirge through a Hiwatt, buried in a cathedral of dirt.
- **Black Metal Frost** — Raw, trebly and frozen; no reverb, no warmth, no mercy.
- **Deathcore Slam** — Sub-heavy slams and a gate that snaps shut like a bear trap.
- **Technical Death** — Surgical, dry and impossibly tight; every note a machine part.
- **Stoner Doom Lead** — Fuzzed-out soloing that melts into a tape echo.
- **Industrial Metal** — A ring-modulated machine riff from a rusted factory floor.
- **Power Metal Lead** — Double-kick brightness with a harmonized delay and a soaring top.
- **Octave Doom** — A wall of sub-octave doom: Diezel gain, RAT grind, and a synth-like lower octave.
- **Sub-Octave Doom** — Big Muff into an Orange with a deep sub-octave — slow, wide and heavier than the room.

## Funk (7)

- **Funk Envelope Machine** — Twin clean into a snappy band-pass envelope filter — chicken-pickin' heaven.
- **Auto-Wah Slide** — A vocal, resonant wah that opens on attack — made for slide and syncopated funk.
- **Wah Machine** — A Twin clean through a vocal envelope wah, compressed and springy — the grease is in the attack.
- **Scratching Post** — Deluxe crunch, a fast FET compressor and a band-pass envelope that quacks on every sixteenth.
- **Funk 45** — A Dumble on the edge with a Vox wah rocking in auto mode and a short analog repeat.
- **Hype Rhythm** — Wide Twin clean, slow phaser and a synced digital repeat — bright, modern rhythm-pop funk.
- **Octave Funk** — A clean Dumble with a discreet octave-up double — single-note lines get a silver top.

## Country (6)

- **Country Twang** — Telecaster snap, a clean amp and a slap-back delay.
- **String Bender Ballad** — Twin sparkle, a slow tremolo and a plate for crying pedal-steel bends.
- **Chicken Pickin'** — Squashed, bright and snappy — every pick attack lands like a rimshot.
- **Bakersfield Buckle** — Bright Twin, a fast compressor and a 95 ms tape slap — the sound of a Tele through a big room.
- **Tele Spurs** — A Klon just kissing a Deluxe, with a plate behind it — modern Nashville clean with teeth.
- **Steel Cry** — Long Opto compression, gentle vibrato and a splashy spring — pedal-steel sustain for guitar.

## Ambient (24)

- **Atmospheric Black** — Tremolo-picked storms dissolving into a shimmering void.
- **Djent Ambient** — Clean, glassy and polyrhythmic; a portal rather than a riff.
- **Ambient Wash** — Clean amp into a huge hall with shimmer and a long filtered delay.
- **Post-Rock Swell** — Violin-like clean with a slow tremolo and a cathedral behind it.
- **Blurred Wall** — Two amps, a fuzz, and every reverb you own — beautiful and blurry.
- **Cinematic Clean** — Wide, dark and slow — perfect for sustained chords under picture.
- **Soft Focus Wall** — A gentle fuzz, a slow wide tremolo and a hall that refuses to close.
- **Looping Halo** — Two tape echoes at different lengths build a slowly evolving loop.
- **Cathedral Drone** — Endless shimmer over a dark clean platform — hold a chord and vanish.
- **Cloud Chamber** — Holstered chorus and a chamber bloom for floating lead lines.
- **Stereo Aurora** — Twin amps hard-panned with a slow auto-pan — a stereo image in motion.
- **Tape Halo** — Warm tape echoes smear the attack into a soft, glowing halo.
- **Glass Harmonics** — Crystal highs, a dimension spread and a shimmer that rings like glass.
- **Midnight Skyline** — Dark jazz clean with a filtered repeat — neon reflected on wet asphalt.
- **Ocean Floor** — A baritone-weight clean drifting through univibe and a submerged hall.
- **Hymn Pad** — Rotary organ motion and a long hall for psalm-like sustained voicings.
- **Echo Bloom** — A clean boost pushes a ping-pong repeat into a blooming plate.
- **Desert Mirage** — Tremolo and spring reverb shimmer over a dusty, treble-forward clean.
- **Weightless Lead** — Envelope wah, a singing lead amp and a delay that hangs in the air.
- **Acoustic Ambient** — Shimmer, chorus and a filtered echo turn a DI acoustic into weather.
- **Shimmer Octave Clean** — A clean Deluxe with an octave-up halo and a slow, glassy shimmer tail.
- **Pitch Bend Pad** — An octave-up pad that swells like a string section, tuned a little sharp for ache.
- **Shoegaze Octave Wall** — Fuzz, chorus and both octaves at once: a blurry, beautiful wall of guitars.
- **Envelope Ambient Swell** — A slow low-pass envelope opens under every chord, then hands it to a shimmering hall.

## Bass (12)

- **Flip-Top Bass** — Deep, firm bass with a gentle compressor and no mud.
- **Bass Fuzz** — Fuzz that keeps the low end: split-blend dirt for heavy bass.
- **Bass DI Clean** — Console-ready bass: flat, compressed and gently saturated.
- **Bass Drive Stack** — A clean amp with an OCD out front: grind without losing the fundamental.
- **Bass Chorus** — Wide, glossy bass chorus — eighties pop and modern worship low end.
- **Slap Compression** — Fast FET squash and a bright top for thumb-and-pop funk bass.
- **Dub Bass** — Filtered repeats and spring splash — bass lines that dissolve into space.
- **Upright Noir** — Dark, woody and finger-noisy — a jazz-club upright heard from the bar.
- **Bass Synth Lead** — Fuzz, envelope wah, chorus and a touch of tape turn a bass into a squelching synth line.
- **Bass Metal** — Parallel clean and HM-2 grit: clank and low end in equal measure.
- **Sub Thump Bass** — Bass DI with a clean sub-octave underneath — weight without mud.
- **Bass Bubble** — A round low-pass envelope that breathes with every note — dub, funk and soul.

## Lead (7)

- **Lead Boost** — Mid-forward solo voice with delay and a long plate tail.
- **Fusion Lead** — Singing Dumble midrange with a touch of compression and space.
- **Harmony Fifth Lead** — Smooth SLO lead doubled a fifth above, with an analog echo trailing behind.
- **Neon Skyline** — JVM lead with a green pedal, wide chorus and a ping-pong delay — an eighties arena in a rack.
- **Glass Cathedral** — Class-A lead with a treble booster and a long plate — glassy, vocal and huge.
- **Fusion Furnace** — Mark-series lead with a dual delay and a breath of compression — precise, singing and fast.
- **Slow Burn** — A Rockerverb with a Tube Driver pushing it and a dark tape echo — fat, slow and dangerous.

## Acoustic (7)

- **Acoustic DI** — Piezo-friendly: no amp colour, just compression, notch and air.
- **Piezo Warmth** — Takes the edge off a bright piezo pickup and makes it sound wooden.
- **Dreadnought Air** — A mic'd dreadnought: body, pick noise and a little room around it.
- **Nashville High-Strung** — Thin, bright and jangly — high-strung sparkle for doubling a track.
- **Fingerstyle Air** — Delicate fingerpicking with a slow compressor and just enough room.
- **Acoustic Blues Tweed** — Piezo into a pushed tweed — honky, woody and made for the Delta.
- **Piezo Stage DI** — A stage-ready acoustic: notch the honk, compress and add a short hall.

## Experimental (6)

- **Static Prayer** — Ring modulation, filtered echoes and shimmer — a guitar turned signal.
- **Broken Radio** — A small amp heard through a dying transistor radio: crushed, unstable and warm.
- **8-Bit Hero** — Chiptune lead: four bits, a hard downsampler, and an octave of fake cartridge magic.
- **Granular Cloud** — Long grains, sharp detune and a shimmering hall turn single notes into weather.
- **Bitcrushed Synth Lead** — A 5150 lead crushed to four bits and stacked with an octave — industrial and mean.
- **Chip Tune Solo** — A tiny amp chopped into cartridge samples, with a bright digital slap behind it.
