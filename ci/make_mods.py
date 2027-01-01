"""A few tiny, valid mods for the measurement run."""
import struct, sys, zipfile

def vpk(path):
    folder, file = path.rsplit('/', 1)
    name, ext = file.rsplit('.', 1)
    tree = ext.encode() + b'\0' + folder.encode() + b'\0' + name.encode() + b'\0'
    tree += struct.pack('<IHHIIH', 0, 0, 0x7fff, 0, 0, 0xffff) + b'\0\0\0'
    return struct.pack('<III', 0x55aa1234, 1, len(tree)) + tree

for name, path in {
    'Neon Haze Skin': 'models/heroes_staging/haze/h.vmdl_c',
    'Golden Seven': 'models/heroes_wip/gigawatt/s.vmdl_c',
    'Minimal HUD': 'panorama/layout/hud.vxml_c',
    'Dark HUD': 'panorama/layout/hud.vxml_c',
    'Quiet Zipline': 'sounds/zipline.vsnd_c',
}.items():
    with zipfile.ZipFile(f'{sys.argv[1]}/{name}.zip', 'w') as z:
        z.writestr('pak01_dir.vpk', vpk(path))
