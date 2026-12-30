# The phone layout's welcome slide

`slide/` is the same slide as the Mac app's: change it there and here together. `web/` lets a page
draw it. `build.sh` writes `screen/public/welcome.wasm`, which is checked in, because the program's
own build does not build it. This is a workspace of its own, outside the program's.

    rustup target add wasm32-unknown-unknown
    tools/welcome-wasm/build.sh
