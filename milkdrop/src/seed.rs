//! Bundled `.milk` presets, written into the user's preset directory on first
//! run (same self-seeding scheme as the AVS plugin). All three are original
//! wac presets — MilkDrop's shipped presets are not redistributed.

use std::path::Path;

/// (file name, contents).
pub const PRESETS: &[(&str, &str)] = &[
    (
        "wac - gentle warp.milk",
        "[preset00]\n\
         fRating=3.0\n\
         fGammaAdj=1.8\n\
         fDecay=0.965\n\
         fWaveScale=1.1\n\
         fWaveAlpha=0.9\n\
         fWarpAnimSpeed=1.0\n\
         fWarpScale=1.3\n\
         nWaveMode=2\n\
         bAdditiveWaves=1\n\
         bWaveThick=1\n\
         zoom=1.005\n\
         warp=0.35\n\
         per_frame_1=zoom = 1.002 + 0.025*bass_att;\n\
         per_frame_2=rot = 0.03*sin(time*0.31);\n\
         per_frame_3=wave_r = 0.55 + 0.45*sin(time*0.933);\n\
         per_frame_4=wave_g = 0.55 + 0.45*sin(time*0.711 + 2.1);\n\
         per_frame_5=wave_b = 0.55 + 0.45*sin(time*0.501 + 4.2);\n\
         per_frame_6=wave_y = 0.5 + 0.05*sin(time*0.42);\n\
         per_pixel_1=zoom = zoom + rad*0.012*bass;\n",
    ),
    (
        "wac - tunnel.milk",
        "[preset00]\n\
         fRating=3.0\n\
         fGammaAdj=2.0\n\
         fDecay=0.98\n\
         fWaveScale=1.0\n\
         fWaveAlpha=0.8\n\
         fWarpScale=1.5\n\
         nWaveMode=0\n\
         bAdditiveWaves=1\n\
         zoom=1.045\n\
         warp=0.12\n\
         wave_x=0.5\n\
         wave_y=0.5\n\
         per_frame_1=dx = 0.004*sin(time*0.47);\n\
         per_frame_2=dy = 0.004*cos(time*0.53);\n\
         per_frame_3=rot = 0.01 + 0.02*treb_att;\n\
         per_frame_4=wave_r = 0.7 + 0.3*sin(time*1.2);\n\
         per_frame_5=wave_g = 0.4 + 0.2*sin(time*0.8+1.0);\n\
         per_frame_6=wave_b = 1.0;\n\
         per_pixel_1=zoom = zoom - rad*0.03;\n",
    ),
    (
        "wac - spin bloom.milk",
        "[preset00]\n\
         fRating=3.0\n\
         fGammaAdj=1.9\n\
         fDecay=0.955\n\
         fWaveScale=1.4\n\
         fWaveAlpha=1.0\n\
         fWarpAnimSpeed=1.6\n\
         fWarpScale=1.1\n\
         nWaveMode=0\n\
         bAdditiveWaves=1\n\
         bWaveThick=1\n\
         ib_size=0.03\n\
         ib_a=0.4\n\
         per_frame_1=q1 = 0.5 + 0.5*sin(time*0.17);\n\
         per_frame_2=rot = 0.05*sin(time*0.4)*q1;\n\
         per_frame_3=zoom = 1.01 + 0.03*bass_att - 0.01*treb_att;\n\
         per_frame_4=warp = 0.2 + 0.6*q1*mid_att;\n\
         per_frame_5=wave_mystery = time*0.2;\n\
         per_frame_6=wave_r = 0.6+0.4*sin(q1*6.28);\n\
         per_frame_7=wave_g = 0.3+0.3*sin(time*0.55);\n\
         per_frame_8=wave_b = 0.8;\n\
         per_frame_9=ib_r = wave_b; ib_g = wave_r; ib_b = wave_g;\n\
         per_pixel_1=rot = rot + 0.04*rad*sin(ang*3 + time*0.5);\n",
    ),
];

/// Write the bundled presets into `dir` unless already present (never
/// overwrites a user-edited copy).
pub fn seed_dir(dir: &Path) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    for (name, body) in PRESETS {
        let path = dir.join(name);
        if !path.exists()
            && let Err(e) = std::fs::write(&path, body)
        {
            tracing::warn!("milkdrop: seeding {name}: {e}");
        }
    }
}
