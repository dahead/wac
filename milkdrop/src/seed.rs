//! Bundled `.milk` presets, written into the user's preset directory on first
//! run (same self-seeding scheme as the AVS plugin). All are original wac
//! presets — MilkDrop's shipped presets are not redistributed.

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
         mv_a=0\n\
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
         nMotionVectorsX=8\n\
         nMotionVectorsY=6\n\
         mv_l=5\n\
         mv_a=0.25\n\
         mv_r=0.3\n\
         mv_g=0.5\n\
         mv_b=1.0\n\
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
         mv_a=0\n\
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
    (
        "wac - orbit glyphs.milk",
        "[preset00]\n\
         fRating=3.0\n\
         fGammaAdj=1.9\n\
         fDecay=0.97\n\
         fWaveAlpha=0\n\
         fWarpAnimSpeed=1.2\n\
         fWarpScale=1.2\n\
         mv_a=0\n\
         zoom=1.012\n\
         warp=0.18\n\
         per_frame_1=q1 = time*0.4;\n\
         per_frame_2=q2 = 0.35 + 0.25*bass_att;\n\
         per_frame_3=rot = 0.015*sin(time*0.37);\n\
         per_pixel_1=zoom = zoom + rad*0.01*bass;\n\
         shapecode_0_enabled=1\n\
         shapecode_0_sides=6\n\
         shapecode_0_num_inst=3\n\
         shapecode_0_rad=0.12\n\
         shapecode_0_a=0.9\n\
         shapecode_0_a2=0\n\
         shapecode_0_border_a=0.5\n\
         shape_0_per_frame1=ang = q1 + instance*2.094;\n\
         shape_0_per_frame2=x = 0.5 + q2*cos(q1 + instance*2.094);\n\
         shape_0_per_frame3=y = 0.5 + q2*sin(q1 + instance*2.094);\n\
         shape_0_per_frame4=r = 0.5+0.5*sin(q1+instance); g = 0.5+0.5*sin(q1*1.3+2+instance); b = 0.9;\n\
         wavecode_0_enabled=1\n\
         wavecode_0_samples=384\n\
         wavecode_0_scaling=1.3\n\
         wavecode_0_smoothing=0.6\n\
         wavecode_0_bDrawThick=1\n\
         wavecode_0_bAdditive=1\n\
         wave_0_per_frame1=t1 = 0.25 + 0.15*sin(time*0.8);\n\
         wave_0_per_point1=x = 0.5 + (0.5+value1)*t1*cos(sample*6.283 + time*0.6);\n\
         wave_0_per_point2=y = 0.5 + (0.5+value1)*t1*sin(sample*6.283 + time*0.6);\n\
         wave_0_per_point3=r = 0.4+0.6*sample; g = 0.9-0.5*sample; b = 0.8; a = 0.85;\n",
    ),
    (
        // A MilkDrop 2 preset: warp + composite pixel shaders (GPU path;
        // falls back to the MD1 pipeline on the CPU/softbuffer backend).
        "wac - shader glow.milk",
        "[preset00]\n\
         MILKDROP_PRESET_VERSION=201\n\
         PSVERSION=2\n\
         PSVERSION_WARP=2\n\
         PSVERSION_COMP=2\n\
         fRating=3.0\n\
         fGammaAdj=1.0\n\
         fDecay=1.0\n\
         fWaveScale=1.2\n\
         fWaveAlpha=0.8\n\
         nWaveMode=0\n\
         bAdditiveWaves=1\n\
         zoom=1.0\n\
         warp=0\n\
         b1n=0\n\
         b1x=1\n\
         b2n=0\n\
         b2x=1\n\
         per_frame_1=q1 = 0.5 + 0.5*sin(time*0.7);\n\
         per_frame_2=q2 = bass_att;\n\
         per_frame_3=wave_r = 0.6 + 0.4*sin(time*1.1);\n\
         per_frame_4=wave_g = 0.6 + 0.4*sin(time*0.8+2.0);\n\
         per_frame_5=wave_b = 1.0;\n\
         warp_1=`shader_body\n\
         warp_2=`{\n\
         warp_3=`    float2 uv2 = uv - 0.5;\n\
         warp_4=`    float ang2 = atan2(uv2.y, uv2.x);\n\
         warp_5=`    float3 n = tex2D(sampler_noise_lq, uv*2 + rand_frame.xy).xyz;\n\
         warp_6=`    uv2 = uv + 0.004*(n.xy - 0.5) + 0.002*float2(cos(ang2+time), sin(ang2+time))*q2;\n\
         warp_7=`    float3 crisp = tex2D(sampler_main, uv2).xyz;\n\
         warp_8=`    ret = lerp(crisp, GetBlur1(uv), 0.12*q1);\n\
         warp_9=`    ret *= 0.97;\n\
         warp_10=`}\n\
         comp_1=`shader_body\n\
         comp_2=`{\n\
         comp_3=`    float3 a = GetPixel(uv);\n\
         comp_4=`    float3 b = GetBlur2(uv);\n\
         comp_5=`    ret = a + 0.35*b*q1;\n\
         comp_6=`    ret *= hue_shader;\n\
         comp_7=`    ret *= saturate(1.2 - rad);\n\
         comp_8=`}\n",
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
