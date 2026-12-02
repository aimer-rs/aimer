![Aimer Logo](.assets/aimer_rust_ui_framework.png)

<div align="center">

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE-MIT)
[![License: APACHE](https://img.shields.io/badge/License-APACHE-blue.svg)](LICENSE-APACHE)
[![Rust Edition: 2024](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](https://www.rust-lang.org)
[![Platform](https://img.shields.io/badge/Platform-macOS%20%7C%20iOS%20%7C%20Android%20%7C%20Web%20%7C%20Linux%20%7C%20Windows-lightgrey.svg)](#platform-support)

**A high-performance, asynchronous, declarative GUI framework for Rust.** 
 
 **A**imer **I**s **M**ade **E**ntirely in **R**ust

</div>

## What is Aimer?


Aimer is the powerful, flexible,framework for building applications. It's provided the tools that can build the powerful and lightweight application.

Learn moew at [Aimer Website](https://aimer.rs)

## Why Aimer

- You need a simple to use UI framework.
- You need a framework that well-tested and design by human brain.
- You need to deploy on all platform.
- You need a consistance looking on all platforms.
- You feel disgusted by the low quality AI slop project.

## Benchmark and Comparison

Benchmark ? who need that ? We prefer build the real thing instead of making comparison with other tools like some **Project** does.

> Practice is the Sole Criterion for Testing Truth

#### Why we mention this ?
 
Because we saw some projects is making comparison with no any clue and regardless of user experiences. We need to improve the framework by using the tools that built by the framework itself so we know where is the weakness. Which api is need some shorthand or helper function. Our's develop experience is reflect to the user's develop experience too.


## Hello World

```rust
fn main() {
  AimerApp::start(
    Container::new()
      .child(
        Text::new("Hello World!")
          .text_align(TextAlign::MidCenter) 
          .text_style(TextStyle::new().color(Color::WHITE))
      )
  );
}
```

## Platform Support

### Tier 1


| Platform       | Graphics Backend            |    Status    |
|:---------------|:----------------------------|:------------:|
| **macOS**      | Metal                       | ✅ Supported |
| **iOS**        | Metal                       | ✅ Supported |
| **Android**    | Vulkan with OpenGL fallback | ✅ Supported |
| **Web (WASM)** | WebGPU with WebGL2 fallback | ✅ Supported |
| **Windows**    | Direct3D 12                 | ✅ Supported |
| **Linux**      | Vulkan with OpenGL fallback | ✅ Supported |

## AI usage


AI tools assist with Aimer's development not brain replacement like some **project** does. Maintainers direct product design and architecture, review changes, and remain responsible for everything that ships.

Contributors are welcome to use AI tools as assist tool. You must understand, review, andvalidate what you submit, explain your decisions, and address feedback. Thesame quality standards apply regardless of how a contribution was produced.

Submit only work you can stand behind. AI-generated code, test results, and claims need verification before they become part of a contribution.

The final merge are perform by Aimer's team after it have been reviewed.

> This is not AI slop project, if there are slops it will be our slop, anyway if you think it's, We `respect` your mind, because We alway respect people :)


## Built with Aimer

### Rust Forum

[**Rust Forum**](https://github.com/Cottons29/rust-forum) is a [**Rust Programming Language Forum**](https://users.rust-lang.org/)'s Client written with Aimer.

![Aimer Logo](.assets/rust-forum-screenshot.png)




### Refractor 

It's a code-editor that provide daily-use coding editor. We built it for find the issue on complex layout, as the result it work without any issue. currently We are using it for daily code editing.

![screenshot of Refrector](.assets/refractor-screenshot.png)

### Saltty

Saltty is a terminal enumator that build using **Aimer**. In Saltty, **Aimer**  handles the entire GUI, platform, input, and rendering layer around the terminal engine. The pty is provided by `wezterm` project and `vte-parsing` is provided by `alacritty` project. It's just simple light and fast, Mostly it enough for our daily use. It's also intergrated into the the Refractor too.

![Saltty is too saltty](.assets/saltty-screenshot.png)



## License

Distributed under the MIT License and APACHE. See [LICENSE-MIT](LICENSE-MIT) and [APACHE](LICENSE-APACHE) for details.
