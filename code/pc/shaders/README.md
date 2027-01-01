# Shaders for Windows

The toolkit's drawing code for Windows needs its shaders compiled by Microsoft's `fxc.exe`, which other systems
don't have. These are the results, made from `shaders.hlsl` of the crate `gpui_renderer_d3d11`. `made-from` is that
file's SHA-256, and `../inside.sh` refuses to build when the crate has another one.

To make them again, take `fxc.exe` and `d3dcompiler_47.dll` for your processor from `c/bin/*/` in the NuGet package
`Microsoft.Windows.SDK.CPP`, and run `make.sh` in a container with Wine (Debian 13 has a recent enough one):

	docker run --rm -v FXC:/fxc:ro -v HLSL:/in:ro -v "$PWD":/out IMAGE sh /out/make.sh
