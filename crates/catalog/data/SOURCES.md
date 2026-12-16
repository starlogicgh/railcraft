# Track system data sources

Dimensions come from manufacturers' published figures. Data files from other
track-planning programs are never used.

Pieces whose geometry is partly inferred carry a `note` in the data file; the
app shows it as a tooltip in the palette.

## Märklin C (`marklin-c.json`) and K (`marklin-k.json`)

Researched 2026-12-16.

- Märklin product pages: `https://www.maerklin.de/en/products/details/article/<article>`
- Märklin Technik-Tipp 406 (slender C geometry, 77.5 / 64.3 mm spacing):
  https://maerklin.de/fileadmin/media/service/faq/Technik-Tipp-406.pdf
- Märklin 24771/24772 leaflet (curved turnout combination drawing)
- Märklin K-track overview: https://www.maerklin.de/en/products/gauge-h0/tracks/k-track
- Märklin Magazin track plan parts lists (2017, 2023)
- Secondary: https://stayathome.ch/maerklin_gleise.htm, Stummiforum geometry threads

Known gaps:

- Curved turnouts (C 24671/24672, 24771/24772; K 2268/2269): the outer route is
  modelled as a straight lead of the parallel spacing followed by the inner arc.
  Märklin publishes only the resulting parallel spacing.
- Turnout diverging routes are modelled as arcs starting at the points (no lead).
  This reproduces Märklin's spacings to within 0.2 mm.
- K 2275 slender double slip: the slip route is approximated.
- Not yet included: flex track (C has none; K 2205), buffer stops, and
  discontinued K pieces (2234, 2235, 2290, 2292, 2293).

## Märklin M (`marklin-m.json`)

Researched 2026-12-16.

- Märklin product pages (discontinued articles still listed):
  `https://www.maerklin.de/en/products/details/article/<article>` — used for 5112,
  5114, 5120, 5128, 5129, 5141, 5142, 5200, 5203, 5205, 5206, 5207, 5208, 5210,
  5211, 5214, 5215
- Thomas Becker, M-Gleis-Nostalgie-Seite (article table, 96.4 / 77.4 / 54.8 / 118 mm
  spacings, 193 mm crossing length): https://drahtkupplung.de/gtbhb2427.html
- Märklin M-Gleise overview (article table with lengths, radii, angles):
  https://www.nietenzähler.de/maerklin-m-gleise-uebersicht/

Known gaps:

- Märklin's pages for the standard turnouts (5117/5118/5119, 5121–5123), 5137 and
  5202 return no data. 5118/5119 use 180 mm and 30° from secondary sources, with the
  diverging radius inferred as R1 from the 96.4 mm spacing; manual turnouts are
  assumed to match the electric ones.
- 5137 (22.5° turnout): the straight length (180 mm) is assumed. Low confidence.
- Curved turnouts 5141/5142: the outer route is modelled as a straight lead of the
  77.4 mm spacing followed by the R1 arc, as for C and K.
- Industrial curve 5120: Märklin gives 286 mm, secondary sources 282.6 mm; 286 mm is used.
- Double slips 5128/5207: slip route shapes are approximated. The 5207/5215 crossing
  diagonal plus one 5208 (8 mm) matches the 5206 chord to 0.03 mm.
- Lengths of the contact/circuit tracks (5104, 5111, 5115, 5127, 5131, 5145, 5146)
  and angles of the function curves (5103, 5105, 5116, 5130, 5147, 5213) come from
  secondary sources only.
- Not yet included: buffer stops (7190/7191), bridges and ramps (7161–7168),
  turntable (7186), crossing-gate track sets (7192, 7390).
