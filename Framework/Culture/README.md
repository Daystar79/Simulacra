# Cultural Templates

Data-only era/region templates that supply the "shared years" a character grew up in —
the compressed chronicle the forward-only Golem engine cannot simulate. Each template
fills fields that already exist on the character card (`Characters/_template.yaml`):
`cultural_bias` (including temporal tracking), `depth_of_knowledge`, `history_anchors`,
and voice `lexicon_terms` / `anachronisms` (mapped to `hard_bans` / banned vocabulary).
The loop runtime references these card fields directly: `build_identity_anchor` carries
`cultural_bias`, `depth_of_knowledge`, and `history_anchors` into every turn's
`identity_anchor`, and the resolve leak check watches `cultural_bias` alongside the
other card-prose fields.

Realm psychology is deliberately **not** set here. A character's realm focus,
latent anchors, and Remnant watches are chosen per character (see
`Framework/Psychology/realm_data.yaml` and the `/build-character` prompt); the
culture template is the water everyone swims in, the realms are the individual shape.

## Granularity

- 1000–1500: 100-year blocks, split where the century was extra active
  (Mongol conquests, Black Death, printing press / fall of Constantinople).
- 1500–1900: 50-year blocks with event splits (revolutions of 1790–1815,
  railway/telegraph age from the 1830s–40s).
- 1900–2020s: one file per decade, keyed to the dominant technological shift.

## Template format

```yaml
culture_id: short_snake_id
era: "1347–1399"
label: "Short human-readable label"
temporal_tracking: cyclic_liturgical | linear_progress | covenant | apocalyptic
cultural_bias: "One paragraph: what this time and place made thinkable."
depth_of_knowledge:
  general: "What ordinary people could know."
  esoteric: "Esoteric / occult / specialist knowledge of the era."
history_anchors:
  - "Era-level events the character would carry."
lexicon_terms: [era-appropriate signature vocabulary]
anachronisms: [terms/concepts that must never appear in the character's speech]
```

## Stacking rule (characters whose lifetime spans multiple templates)

A character of age N in setting year Y draws from every template whose era
overlaps [Y − N, Y]. On conflict, precedence is:

1. **Present-tense fields** (`cultural_bias` core, `temporal_tracking`, present
   `lexicon_terms`) come from the **latest** template in the stack — you speak the
   present. Example: a 30-year-old in 2026 speaks 2020s vocabulary, not 1990s.
2. **Formative fields** come from the template(s) covering roughly ages 0–18:
   childhood-era `cultural_bias` assumptions, earliest `history_anchors`, and that
   era's `depth_of_knowledge` as the baseline. These persist as the character's
   "accent" — what they take for granted because it was true when they were young.
3. **`history_anchors` accumulate** across the whole stack, tagged with their era,
   weighted toward the formative years and the most recent block.
4. **`anachronisms` are per-era, not per-character.** A character knows everything up
   to the setting year; an older template's anachronism list only bans things that
   did not exist in the era being *depicted*, not in the character's own knowledge.

Worked example — age 30 in 2026 (lifetime 1996–2026, stack: 1990s, 2000s, 2010s, 2020s):
present voice and `temporal_tracking` from `2020_pandemic_ai`; formative assumptions
and childhood anchors from `1990_web`; `history_anchors` from all four, weighted to
1990s/2000s (formative) and 2020s (recent); `anachronisms` only constrain speech about
pre-1996 eras.

## Religion templates (`religions/`)

Era templates say what a time and place made thinkable; religion templates
(`religions/*.yaml`) say what a faith community believes and practices. A character
typically stacks **one era template chain plus one religion template** — e.g.
`1440_printing_age` + `roman_catholic` is a very different person from
`1850_second_industrial` + `eastern_orthodox_russian`.

Precedence when an era and a religion template disagree:

1. The **religion template wins on worship, belief, and religious practice** fields
   (`core_beliefs`, `practices`, religious `lexicon_terms`).
2. The **era template still wins on civic life**: present-tense vocabulary, civic
   `cultural_bias`, and `temporal_tracking` for non-religious timekeeping (religious
   calendars — lunar Islamic, liturgical Christian — govern the character's own holy days).
3. `depth_of_knowledge.esoteric` merges: era esoterica + the religion's own.

Religion template format: `religion_id`, `label`, `core_beliefs`, `practices`,
`temporal_tracking`, `cultural_bias`, `depth_of_knowledge.esoteric`, `lexicon_terms`,
`anachronisms`.

### Religion index

| File | Tradition |
|:---|:---|
| `religions/roman_catholic.yaml` | Roman Catholic |
| `religions/eastern_orthodox_russian.yaml` | Russian Orthodox |
| `religions/protestant.yaml` | Protestant (Lutheran / Anglican / Reformed) |
| `religions/sunni_islam.yaml` | Sunni Islam |
| `religions/shia_islam.yaml` | Shia Islam |
| `religions/judaism.yaml` | Judaism |
| `religions/hinduism.yaml` | Hinduism |
| `religions/buddhism.yaml` | Buddhism |
| `religions/chinese_traditions.yaml` | Confucian / Daoist / folk Chinese religion |
| `religions/shinto.yaml` | Shinto |
| `religions/african_diaspora.yaml` | Santería / Vodou / Candomblé |
| `religions/modern_secular.yaml` | Modern secular / non-religious |

## Esoteric movement templates (`esoteric/`)

1800s-forward esoteric orders, cults, and new religious movements large enough
to have impacted history (each file carries a `historical_impact` field saying how).
An esoteric template can **occupy the religion slot** for a character (a Golden Dawn
adept, a sannyasin) or **layer over a religion template** (a Catholic raised in
Spiritualism). Format: the religion format plus `movement_id`, `founded`, `peak`,
`historical_impact`.

### Esoteric index

| File | Founded | Impact anchor |
|:---|:---|:---|
| `esoteric/spiritualism_1848.yaml` | 1848 | Mass 19th-c. movement; shaped psychology and fed Theosophy/Golden Dawn |
| `esoteric/theosophical_society_1875.yaml` | 1875 | East–West esoteric bridge; spawned the 20th-c. occult revival |
| `esoteric/hermetic_brotherhood_of_luxor_1884.yaml` | 1884 | HB&L — shaped Crowley's Thelema and ceremonial magic |
| `esoteric/golden_dawn_1888.yaml` | 1888 | Template for modern Western occult orders; Wicca lineage |
| `esoteric/oto_thelema_1904.yaml` | 1904 | Thelema; shaped Wicca, Satanism, modern occult; still active |
| `esoteric/anthroposophy_1912.yaml` | 1912 | Waldorf schools, biodynamic farming, Camphill worldwide |
| `esoteric/scientology_1954.yaml` | 1954 | Operation Snow White; IRS exemption 1993; anti-cult discourse |
| `esoteric/peoples_temple_1955.yaml` | 1955 | Jonestown 1978, 918 dead — largest cult mass death |
| `esoteric/transcendental_meditation_1958.yaml` | 1958 | Mainstreamed meditation in the West (Beatles, 1968) |
| `esoteric/church_of_satan_1966.yaml` | 1966 | Defined pop-culture Satanism; 1980s Satanic panic |
| `esoteric/hare_krishna_iskcon_1966.yaml` | 1966 | Krishna devotion in the West; Concert for Bangladesh 1971 |
| `esoteric/rajneesh_movement_1970.yaml` | 1970s | Rajneeshpuram commune; 1984 The Dalles bioterror (largest in US history) |
| `esoteric/aum_shinrikyo_1984.yaml` | 1984 | 1995 Tokyo subway sarin — deadliest attack in Japanese history |
| `esoteric/heavens_gate_1974.yaml` | 1974 | 1997 Hale-Bopp mass suicide, 39 dead; changed cult media coverage |
| `esoteric/nxivm_1998.yaml` | 1998 | Raniere 2019 sex-trafficking conviction; modern cult-prosecution template |

## Index

| File | Era | Defining shift |
|:---|:---|:---|
| `1000_early_medieval.yaml` | 1000–1099 | Feudal consolidation, monastic learning |
| `1100_high_medieval_crusades.yaml` | 1100–1199 | Crusades, towns, universities |
| `1200_high_medieval.yaml` | 1200–1257 | Scholastic peak, pre-Mongol world |
| `1260_mongol_age.yaml` | 1258–1299 | Pax Mongolica, sack of Baghdad, Yuan China |
| `1300_late_medieval.yaml` | 1300–1346 | Little ice age, Great Famine, Hundred Years' War |
| `1350_black_death.yaml` | 1347–1399 | Black Death, labor upheaval, Timur |
| `1400_late_scholastic.yaml` | 1400–1439 | Conciliarism, Hussite wars, Joan of Arc |
| `1440_printing_age.yaml` | 1440–1499 | Printing press, fall of Constantinople, Columbus |
| `1500_renaissance_reformation.yaml` | 1500–1549 | Humanism, Luther, conquest of the Americas |
| `1550_age_of_confession.yaml` | 1550–1599 | Wars of religion, global silver, Shakespeare |
| `1600_scientific_revolution.yaml` | 1600–1649 | Thirty Years' War, Galileo, new physics |
| `1650_absolutism.yaml` | 1650–1699 | Louis XIV, Newton, Westphalia |
| `1700_enlightenment.yaml` | 1700–1749 | Reason, empire, peak Atlantic slave trade |
| `1750_industrial_prelude.yaml` | 1750–1789 | Steam engine, Seven Years' War, Atlantic revolutions |
| `1790_revolutions.yaml` | 1790–1814 | Napoleon, Haiti, Congress of Vienna |
| `1815_railway_age.yaml` | 1815–1849 | Rail, telegraph, revolutions of 1830/1848 |
| `1850_second_industrial.yaml` | 1850–1899 | Steel, electricity, Darwin, empire |
| `1900_early_tech.yaml` | 1900–1909 | Aviation, radio, relativity |
| `1910_war_revolution.yaml` | 1910–1919 | WWI, Russian Revolution, Spanish flu |
| `1920_mass_media.yaml` | 1920–1929 | Radio, sound cinema, the crash |
| `1930_depression_war.yaml` | 1930–1939 | Depression, totalitarianism, WWII begins |
| `1940_atomic_coldwar.yaml` | 1940–1949 | Atomic bomb, Cold War, first computers |
| `1950_tv_space.yaml` | 1950–1959 | Television, H-bomb, Sputnik |
| `1960_space_computers.yaml` | 1960–1969 | Moon landing, civil rights, ARPANET |
| `1970_microprocessor.yaml` | 1970–1979 | Microprocessor, oil shocks, punk |
| `1980_personal_computer.yaml` | 1980–1989 | PC, TCP/IP, fall of the Wall |
| `1990_web.yaml` | 1990–1999 | World Wide Web, post-Cold War |
| `2000_mobile_social.yaml` | 2000–2009 | Smartphones, social media, 9/11 |
| `2010_cloud_platforms.yaml` | 2010–2019 | Cloud, platforms, Arab Spring, deep learning |
| `2020_pandemic_ai.yaml` | 2020–2029 | COVID-19, generative AI, remote work |
