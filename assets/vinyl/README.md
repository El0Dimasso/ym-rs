# Спрайты тонарма для винил-оверлея

Все PNG — 32bpp ARGB (straight alpha, прозрачный фон, мягкая тень встроена). Встраиваются в exe через `include_bytes!`.

| Файл | id скина | PNG | Пивот, px | `arm_len`, px | `alpha0`, ° | Остриё, px |
|---|---|---|---|---|---|---|
| `tonearm.png` (+ `tonearm.svg`) | `chrome` | 384×960 | (192, 168) | 698.666 | 91.575 | (172.8, 866.4) |
| `tonearm-classic.png` (+ `.svg`) | `classic` | 384×960 | (192, 168) | 698.666 | 91.575 | (172.8, 866.4) |
| `tonearm-photo.png` | `photo` | 432×1301 | (201, 300) | 698.666 | 90.0 | (201, 998.67) |

- `alpha0` — направление «пивот → остриё» в экранных градусах при нулевом повороте (0° = +x, 90° = вниз, плюс — по часовой).
- Отрисовка для направления руки `ang` (радианы): `k = arm_len_px / skin.arm_len`, `translate(pivot)`, `rotate(ang.to_degrees() − skin.alpha0_deg)`, `dst = (-pivot.x·k, -pivot.y·k, w·k, h·k)`.
- Подробности о спрайтах тонарма и превью — в исходных материалах проекта.

## Лицензии

- `tonearm.png` и `tonearm-classic.png` — на базе тонарма из компонента vinyl-player от vividsites (<https://www.vividsites.app/components/vinyl-player>), MIT-0. `tonearm.png` — рестайл под тему ym-rs; `tonearm-classic.svg` — оригинальная палитра в том же боксе.
- `tonearm-photo.png` — кадр `4359-002@2x.webp` из madebyalexander/vinyl-deck (MIT), приведён к вертикали и обрезан.
