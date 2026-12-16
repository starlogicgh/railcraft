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
