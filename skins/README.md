# Skins

Skin archives (`.wsz`) are **not bundled in this repository** — they are copyrighted
by their original authors. This directory is intentionally empty in a fresh clone
(`.wsz` files here are git-ignored).

## Get the default skins

```bash
scripts/fetch-skins.sh          # downloads the public defaults into this folder
```

That fetches two skins from the [Winamp Skin Museum](https://skins.webamp.org/):

| File | Style | Role |
| --- | --- | --- |
| `base-2.91.wsz` | Winamp 2 | default skin (`cargo run -p app` loads this) |
| `Winamp3_Classified_v5.5.wsz` | Winamp 3 | alternate; press `s` in-app to hot-swap |

On Windows: `pwsh scripts/fetch-skins.ps1`.

## Using other skins

WAC reads any classic `.wsz` skin. Browse the museum at <https://skins.webamp.org/>,
download a `.wsz`, then either launch with it directly (`wac path/to/skin.wsz`) or drop
it in this folder and press `s` in the app to cycle through.
