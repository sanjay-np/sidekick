# Where the avatar comes from

Official SD Unity-chan by Unity Technologies Japan, under the Unity-chan License 3.0 (UCL 3.0).
Downloading and using these files means accepting that licence. Credit to show: **© Unity Technologies Japan/UCL**

Fetched on 2026-12-26 into `work/download/` (not kept in the project):

| File | URL | sha256 |
|---|---|---|
| SD Unity-chan 3D Model Data_v3.1.unitypackage | https://unity3d.jp/unity-chan_contents/download.php?id=SDUnityChan&v=3.1 | `9989064e7b761b6c534c435a68cca2899d2e419a6bb185d2f80790c93c8afbc7` |
| UCL3.0.zip (licence documents, logo guideline) | https://unity3d.jp/unity-chan_contents/download.php?id=UnityChanLicenseDoc&v=3.0 | `661d4d03d4963906310e157c738832d16fb8bde5b91275749a80ab218f97a29c` |
| UnityChanLicenseLogo.zip | https://unity3d.jp/unity-chan_contents/download.php?id=UnityChanLicenseLogo&v=1.0 | `6929f0665d480503a765c4954263ab02e7c786d1e09466eed60c41e0b8df0f3a` |

Used from the package, all under `Assets/UnityChan/SD Unity-chan 3D Model Data/`:

- `Models/SD_unitychan_generic.fbx`: the model
- `Animators/SD_unitychan_motion_Generic.fbx`: her motions (clip ranges are in its `.meta`)
- `Textures/UnityChan/utc_all2.tga` and `utc_all2_outline_width_map.png`
- `Materials/UnityChan/*.mat`: read for their shading values only
- `FaceAnimations/Generic/*.anim`: read for the face shape combinations only

Nothing else in the package is used: no scripts, shaders, scenes or stage art. No program from it is run.
The licence forbids using her as training or input data for AI image generation.

The pictures in `assets/unity-chan/` are rendered from these files. Walk, idle and land use her included motions;
sit, sulk, sleep, wake, wave, happy, annoyed, held and most of fall and look are posed in `clips.py`.
So are sitdown, sitblink, sitlook, sitsway, sitpat, sitthink, stretch, yawn, preen, pat, think and dizzy;
turn, rock, sneeze, trip, cheer, slump, nightwave, nod, talk, sittalk, hark, sithark, sitread, sittea and sitlaptop; and also
headphones, listen and dance. The headphones, the book, the cup and the laptop are our own props, modelled in code in
`render.py` and `props.py`, not part of the official files.
For annoyed, sulk, held, sleep and wake, `render.py` also makes stronger brows, cheeks, mouths and closed eyes out of
her official face shapes, and deepens her painted blush.

Rebuild:

    python3 -I tools/avatar/unpack.py work/download/model/SDUnityChan.unitypackage work/model
    tools/avatar/blender.sh tools/avatar/render.py all --out work/render
    python3 tools/avatar/pack.py work/render assets/unity-chan      # licence files are read from work/licence/
    python3 tools/avatar/check_pack.py assets/unity-chan
    python3 tools/avatar/overview.py assets/unity-chan work/preview
