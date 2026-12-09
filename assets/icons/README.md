# Beacon Icons

`beacon-icons.ttf` is built into the program and drawn where the icon
font the settings name is not installed: on Windows that font is Segoe
Fluent Icons, which other systems do not have.

It is a subset of Microsoft's Fluent UI System Icons
(<https://github.com/microsoft/fluentui-system-icons>, the file
`fonts/FluentSystemIcons-Regular.ttf`), under the MIT licence in
`LICENSE`. Each glyph sits at the code point of the Segoe Fluent Icons
glyph it stands in for, so the program names its icons one way
everywhere. All are the `ic_fluent_<name>_20_regular` drawings:

| Code point | Name | Code point | Name |
|---|---|---|---|
| E70D | chevron_down | E771 | paint_brush |
| E70E | chevron_up | E790 | color |
| E70F | edit | E7A7 | arrow_undo |
| E710 | add | E7C4 | window_multiple |
| E711 | dismiss | E8BB | dismiss |
| E713 | settings | E8D2 | text_font |
| E721 | search | E8F1 | library |
| E738 | subtract | E921 | subtract |
| E73E | checkmark | E922 | maximize |
| E756 | window_console | E923 | square_multiple |
| E765 | keyboard | E946 | info |
| | | E99A | bot |

An icon the program starts to use has to be added here: subset the
font again with the new glyph at its Segoe code point, and name the
family `Beacon Icons`.
