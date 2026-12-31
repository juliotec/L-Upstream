# DirectX-Headers

Microsoft's Direct3D 12 headers, MIT-licensed (`LICENSE`, Copyright (c) Microsoft Corporation), from
<https://github.com/microsoft/DirectX-Headers>, tag `v1.620.2`, commit `61c7718954ec73dbdd43c723240fe1a0452a3724`.

Only what the Direct3D 12 back end (`gpu/d3d12`, docs/d3d12.md) includes is here, at upstream's paths: `directx/d3d12.h`
with the four headers it includes, and `dxguids/dxguids.h` (the interfaces' IDs for MinGW's `__uuidof`). llvm-mingw's own
`d3d12.h` stops at `ID3D12Device9`; DXGI's headers are llvm-mingw's. Nothing of it is linked or shipped: the headers are
read by the compiler alone, in a build with Direct3D 12 turned on.

The files are upstream's, unmodified but for their line endings: upstream stores some with CRLF, and this repository keeps
text files with LF (`.gitattributes`). With CRLF put back where the table says so they are upstream's blobs byte for byte.

| File | Upstream's git blob | CRLF upstream |
|---|---|---|
| `LICENSE` | `44378268be1b87777827ab64b1ea2d98e808850e` | yes |
| `include/dxguids/dxguids.h` | `dfe7def1074e3d87578ff3aeb488d4bb184b6f4c` | no |
| `include/directx/d3d12.h` | `7488381df55e64bf11854263228d1d97fc2e7dc9` | yes |
| `include/directx/d3d12sdklayers.h` | `c760bf1d69765313edf6e099ca06155000fd9dc1` | yes |
| `include/directx/d3dcommon.h` | `ac512539c1353db156c40b4d8f983d09be737d6d` | yes |
| `include/directx/dxgicommon.h` | `51ad4915cccef9c67f04c2f9fc62a4331ee68d88` | yes |
| `include/directx/dxgiformat.h` | `28f087f6594d204f66d1d3174b033933e7877eda` | yes |

Nothing in this folder is edited. A change belongs in a new folder with its own note, per `CONTRIBUTING.md`.

tree-sha256: 0fcda26c56ea57b8c755fceb931b1fa868ae4da4826c47424390e9670eb07c0f
