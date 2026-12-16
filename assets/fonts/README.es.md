[English](README.md) | **Español**

# Fuentes incluidas

Las familias TTF están bajo la [SIL Open Font Licence 1.1](https://openfontlicense.org/) —
un recurso de datos, no código enlazado, por lo que no aparecen en el grafo de licencias de `cargo deny`.
El texto de la licencia se distribuye junto a ellas, que es todo lo que pide OFL-1.1 §2.

| archivo | origen |
|---|---|
| `Onest-{Light,Regular,Medium,SemiBold,Bold,ExtraBold}.ttf` | la única tipografía del shell: instanciadas por `gen_onest.py` a partir de `Onest[wght].ttf` de Google Fonts en `wght=300..800`, con los dígitos `tnum` por defecto. El shell incluye Regular/Medium/SemiBold; la pantalla de bienvenida añade Light; Bold/ExtraBold son del logotipo (`ec-welcome/assets/gen_logo.py`) |
| `InstrumentSans-{Regular,Medium,SemiBold}.ttf` | el shell ya no las usa; se conservan solo porque `apotheosis/` aún las incluye |
| `JetBrainsMono-{Regular,Medium}.ttf` | JetBrains Mono, estáticas originales. Ya no es tipografía de interfaz: solo la fuente de los atlas del HUD y de la interfaz confiable |

`LICENSE-Spleen.txt` (BSD-2-Clause) cubre los glifos 8x16 de Spleen 2.1.0 que
`abyss/crates/ec-abyss-render/src/font.rs` incluye como una tabla, compilada
en lugar de cargada (ADR 0009). Aquí no se
distribuye ningún archivo de Spleen; el encabezado de la tabla explica cómo regenerarla a partir del BDF del upstream.

`hud/{title,body,readout}-{1x,2x}.a8` son la tipografía del HUD de anotaciones: Onest
proporcional, prerrasterizada en atlas de cobertura de 8 bits mediante `ec-assetgen hud-atlas`
(`sh hud/gen_hud.sh`; el orden de celdas está en `hud/charset.txt`), compilados en
`abyss/crates/ec-abyss-render/src/hud_font.rs` (ADR 0071). Cada archivo empieza por un
encabezado `HUD3` de 8 bytes (ancho de celda, alto de celda, margen izquierdo, ascenso), una
tabla de avances de 2 bytes por celda (1/64 px, medidos al tamaño nominal) y 435 celdas. Griego,
matemáticas y flechas no están en Onest; esas celdas vienen de JetBrains Mono al mismo tamaño.
Las últimas 11 son celdas compuestas en U+E000..U+E00A: una letra base con un signo combinante
encima (ADR 0083). Solo para el HUD de anotaciones; la tipografía confiable sigue siendo solo ASCII.
Regenera con `sh assets/fonts/hud/gen_hud.sh`; falla ante cualquier punto de código que falte
en ambas tipografías.

`trusted/jbm-{1,2,3}x.bin` son la tipografía de la interfaz confiable (avisos, el panel de
emergencia, la tarjeta de la ranura de commit): JetBrains Mono Regular y luego Medium, ASCII
imprimible, un byte de cobertura por píxel en celdas exactas de `8s x 16s`, compiladas en
`abyss/crates/ec-abyss-render/src/glyphs.rs` (ADR 0009). Regenera con
`python3 -I assets/fonts/trusted/gen_glyphs.py` (Pillow con FreeType); la
salida es idéntica byte a byte al repetirla.

Instancias estáticas en lugar de la fuente variable, a propósito: iced resuelve una tipografía
por familia y peso, y una fuente variable entregada completa es una sola tipografía con su
peso por defecto — cada etiqueta saldría en 400 y las distinciones 500/600 del diseño
desaparecerían en silencio.

Para regenerar las estáticas de Onest (requiere fontTools):

```
python3 -I assets/fonts/gen_onest.py ruta/a/'Onest[wght].ttf' assets/fonts
```

Instancia cada peso, fija los name IDs 1/2/4/6 (familia `Onest`, subfamilia el nombre del peso) y
redirige los dígitos del cmap a los glifos `tnum` de la fuente (`zero.tf`..`nine.tf`), porque iced
no puede activar características OpenType. Onest cubre latín, latín extendido y cirílico; no griego, CJK, árabe ni índicas.
