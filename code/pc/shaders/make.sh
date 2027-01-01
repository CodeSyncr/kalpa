# Runs in a container with Wine: see README.md. /fxc has fxc.exe, /in has shaders.hlsl, /out gets the results.
set -e
export WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml=;d3dcompiler_47=n"
cp /fxc/* /in/shaders.hlsl /tmp/ && cd /tmp
for m in quad opaque_quad shadow path_tile underline monochrome_sprite subpixel_sprite polychrome_sprite; do
	for s in vertex:vs fragment:ps; do
		p=${s#*:}
		wine fxc.exe /nologo /T ${p}_4_1 /E ${m}_${s%:*} /O3 /Fo ${m}_$p.cso shaders.hlsl
	done
done
cp ./*.cso /out/
sha256sum shaders.hlsl | cut -d' ' -f1 > /out/made-from
