//! Luau `ui` global: immediate-mode widgets drawn on the UI layer.
//!
//! ```lua
//! function render()
//!     if ui.button("start", 10, 10, 200, 40, "Start") then start_game() end
//!     volume = ui.slider("volume", 10, 60, 200, 20, volume, 0, 1)
//!     music = ui.checkbox("music", 10, 90, 20, music)
//! end
//! ```

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use mlua::{Function, Lua, Table, Value};
use spark_core::ui::{Flex, FlexAlign, FlexItem, FlexJustify};
use spark_core::{Rect, Vec2};

use crate::convert::*;

/// Widget ids: any string or integer that stays the same between frames.
fn widget_id(v: &Value, what: &str) -> LuaResult<u64> {
    let mut h = DefaultHasher::new();
    match v {
        Value::String(s) => s.as_bytes().hash(&mut h),
        Value::Integer(i) => i.hash(&mut h),
        Value::Number(n) if n.fract() == 0.0 => (*n as i64).hash(&mut h),
        _ => {
            return Err(rt(format!(
                "{what}: the first argument is the widget id (a string or an integer that stays the same every frame), got {}",
                v.type_name()
            )));
        }
    }
    Ok(h.finish())
}

/// The name of a widget id as the game wrote it (what tests and tools look it up by).
fn widget_name(v: &Value) -> String {
    match v {
        Value::String(s) => s.to_string_lossy().to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => (*n as i64).to_string(),
        _ => String::new(),
    }
}

fn color_or(v: &Value, default: spark_core::Color, what: &str) -> LuaResult<spark_core::Color> {
    if v.is_nil() { Ok(default) } else { to_color(v, what) }
}

pub(crate) fn install(lua: &Lua) -> LuaResult<()> {
    let ui = lua.create_table()?;

    ui.set(
        "theme",
        lua.create_function(|lua, options: Option<Table>| {
            let mut style = spark_core::ui::UiStyle::default();
            let colors = [
                ("panel", &mut style.panel),
                ("widget", &mut style.widget),
                ("widget_hover", &mut style.widget_hover),
                ("widget_pressed", &mut style.widget_pressed),
                ("border", &mut style.border),
                ("track", &mut style.track),
                ("fill", &mut style.fill),
                ("fill_hover", &mut style.fill_hover),
                ("check", &mut style.check),
                ("text", &mut style.text),
                ("focus", &mut style.focus),
            ];
            let mut colors: std::collections::BTreeMap<_, _> = colors.into_iter().collect();
            for entry in options.iter().flat_map(|options| options.pairs::<String, Value>()) {
                let (key, value) = entry?;
                let what = format!("ui.theme: {key}");
                if key == "button_text_size" {
                    style.button_text_size = positive(to_num(&value, &what)?, &what)?;
                } else if let Some(color) = colors.get_mut(key.as_str()) {
                    **color = to_color(&value, &what)?;
                } else {
                    return Err(rt(format!("ui.theme: unknown option '{key}'")));
                }
            }
            with(lua, |w| {
                w.ui.style = style;
                Ok(())
            })
        })?,
    )?;

    ui.set(
        "panel",
        lua.create_function(|lua, (Num(x), Num(y), Num(width), Num(height), bg, border): (Num, Num, Num, Num, Value, Value)| {
            with(lua, |w| {
                let bg = color_or(&bg, w.ui.style.panel, "ui.panel color")?;
                let border = if border.is_nil() { None } else { Some((1.0, to_color(&border, "ui.panel border")?)) };
                Ok(w.ui.panel(&mut w.canvas, Rect::new(x, y, width, height), bg, border))
            })
        })?,
    )?;

    ui.set(
        "button",
        lua.create_function(|lua, (id, Num(x), Num(y), Num(width), Num(height), text): (Value, Num, Num, Num, Num, String)| {
            let name = widget_name(&id);
            let id = widget_id(&id, "ui.button")?;
            with(lua, |w| {
                w.ui.note_widget(id, name, "button", Rect::new(x, y, width, height), &text);
                Ok(w.ui.button(&mut w.canvas, id, Rect::new(x, y, width, height), &text))
            })
        })?,
    )?;

    ui.set(
        "label",
        lua.create_function(|lua, (Num(x), Num(y), text, ONum(size), color): (Num, Num, String, ONum, Value)| {
            with(lua, |w| {
                let color = color_or(&color, w.ui.style.text, "ui.label color")?;
                w.ui.label(&mut w.canvas, Vec2::new(x, y), &text, size.unwrap_or(16.0), color);
                Ok(())
            })
        })?,
    )?;

    ui.set(
        "image",
        lua.create_function(|lua, (Num(x), Num(y), Num(width), Num(height), texture): (Num, Num, Num, Num, Value)| {
            with(lua, |w| {
                let tex = crate::draw::texture_of(w, &texture, "ui.image")?;
                w.ui.image(&mut w.canvas, Rect::new(x, y, width, height), tex);
                Ok(())
            })
        })?,
    )?;

    ui.set(
        "slider",
        lua.create_function(
            |lua,
             (id, Num(x), Num(y), Num(width), Num(height), Num(value), ONum(min), ONum(max)): (
                Value,
                Num,
                Num,
                Num,
                Num,
                Num,
                ONum,
                ONum,
            )| {
                let name = widget_name(&id);
                let id = widget_id(&id, "ui.slider")?;
                let (min, max) = (min.unwrap_or(0.0), max.unwrap_or(1.0));
                with(lua, |w| {
                    let rect = Rect::new(x, y, width, height);
                    let value = w.ui.slider(&mut w.canvas, id, rect, value, min, max).unwrap_or(value);
                    w.ui.note_widget(id, name, "slider", rect, "");
                    w.ui.note_range(id, value, min.min(max), max.max(min));
                    Ok(value)
                })
            },
        )?,
    )?;

    ui.set(
        "checkbox",
        lua.create_function(|lua, (id, Num(x), Num(y), Num(size), checked): (Value, Num, Num, Num, bool)| {
            let name = widget_name(&id);
            let id = widget_id(&id, "ui.checkbox")?;
            with(lua, |w| {
                let rect = Rect::new(x, y, size, size);
                let checked = w.ui.checkbox(&mut w.canvas, id, rect, checked).unwrap_or(checked);
                w.ui.note_widget(id, name, "checkbox", rect, if checked { "checked" } else { "" });
                Ok(checked)
            })
        })?,
    )?;

    ui.set(
        "progress",
        lua.create_function(|lua, (Num(x), Num(y), Num(width), Num(height), Num(progress), color): (Num, Num, Num, Num, Num, Value)| {
            with(lua, |w| {
                let color = color_or(&color, w.ui.style.fill, "ui.progress color")?;
                w.ui.progress(&mut w.canvas, Rect::new(x, y, width, height), progress, color);
                Ok(())
            })
        })?,
    )?;

    for (kind, multi) in [("text_field", false), ("text_area", true)] {
        ui.set(
            kind,
            lua.create_function(
                move |lua, (id, Num(x), Num(y), Num(width), Num(height), text, opts): (Value, Num, Num, Num, Num, String, Option<Table>)| {
                let name = widget_name(&id);
                let what = format!("ui.{kind}");
                let id = widget_id(&id, &what)?;
                let (mut hint, mut max) = (String::new(), if multi { 16000.0 } else { 1000.0 });
                for pair in opts.iter().flat_map(|t| t.pairs::<String, Value>()) {
                    let (k, v) = pair?;
                    match k.as_str() {
                        "hint" => hint = to_str(&v, &format!("{what}: hint"))?,
                        "max" => {
                            let field = format!("{what}: max");
                            max = positive(to_num(&v, &field)?, &field)?;
                        }
                        _ => return Err(rt(format!("{what}: unknown option '{k}' (allowed: hint, max)"))),
                    }
                }
                with(lua, |w| {
                    let rect = Rect::new(x, y, width, height);
                    let e = if multi { w.ui.text_area(&mut w.canvas, id, rect, &text, &hint, max as usize) }
                        else { w.ui.text_field(&mut w.canvas, id, rect, &text, &hint, max as usize) };
                    let value = e.changed.unwrap_or(text);
                    w.ui.note_widget(id, name, kind, rect, &value);
                    if !hint.is_empty() {
                        w.ui.describe_widget(id, hint);
                    }
                    Ok((value, e.submitted))
                })
                },
            )?,
        )?;
    }

    ui.set(
        "scroll",
        lua.create_function(
            |lua, (id, Num(x), Num(y), Num(width), Num(height), Num(content), body): (Value, Num, Num, Num, Num, Num, Function)| {
                let name = widget_name(&id);
                let id = widget_id(&id, "ui.scroll")?;
                let rect = Rect::new(x, y, width, height);
                with(lua, |w| {
                    w.ui.note_widget(id, name, "scroll", rect, "");
                    Ok(())
                })?;
                let offset = with(lua, |w| Ok(w.ui.begin_scroll(&mut w.canvas, id, rect, content)))?;
                let r = body.call::<()>(y - offset);
                with(lua, |w| Ok(w.ui.end_scroll(&mut w.canvas)))?;
                r
            },
        )?,
    )?;

    ui.set(
        "split",
        lua.create_function(
            |lua,
             (Num(x), Num(y), Num(width), Num(height), direction, sizes, ONum(gap)): (
                Num,
                Num,
                Num,
                Num,
                String,
                Vec<Value>,
                ONum,
            )| {
                let vertical = match direction.as_str() {
                    "column" => true,
                    "row" => false,
                    d => return Err(rt(format!("ui.split: direction must be \"column\" or \"row\", got '{d}'"))),
                };
                let mut list = Vec::new();
                for s in &sizes {
                    list.push(match s {
                        Value::String(s) => {
                            let t = s.to_string_lossy();
                            let n = t.strip_suffix('*').map(|n| if n.is_empty() { Ok(1.0) } else { n.parse::<f32>() });
                            match n {
                                Some(Ok(n)) if n > 0.0 && n.is_finite() => -n,
                                _ => return Err(rt(format!("ui.split: a size is a number or \"*\" / \"2*\", got \"{t}\""))),
                            }
                        }
                        v => non_negative(to_num(v, "ui.split: size")?, "ui.split: size")?,
                    });
                }
                let cells = spark_core::ui::split(Rect::new(x, y, width, height), vertical, &list, gap.unwrap_or(0.0));
                let out = lua.create_table()?;
                for c in cells {
                    let t = lua.create_table()?;
                    t.set("x", c.x)?;
                    t.set("y", c.y)?;
                    t.set("w", c.w)?;
                    t.set("h", c.h)?;
                    out.push(t)?;
                }
                Ok(out)
            },
        )?,
    )?;

    ui.set(
        "flex",
        lua.create_function(|lua, (Num(x), Num(y), Num(width), Num(height), options): (Num, Num, Num, Num, Value)| {
            let options = match options {
                Value::Table(t) => t,
                v => return Err(rt(format!("ui.flex: options must be a table, got {}", v.type_name()))),
            };
            let mut layout = Flex::default();
            let mut items = Value::Nil;
            for pair in options.pairs::<String, Value>() {
                let (key, value) = pair?;
                let what = format!("ui.flex: {key}");
                match key.as_str() {
                    "direction" => {
                        layout.column = match to_str(&value, &what)?.as_str() {
                            "row" => false,
                            "column" => true,
                            d => return Err(rt(format!("ui.flex: direction must be \"row\" or \"column\", got '{d}'"))),
                        };
                    }
                    "gap" => layout.gap = non_negative(to_num(&value, &what)?, &what)?,
                    "padding" => {
                        let p = non_negative(to_num(&value, &what)?, &what)?;
                        layout.padding = [p, p, p, p];
                    }
                    "align" => {
                        layout.align = match to_str(&value, &what)?.as_str() {
                            "start" => FlexAlign::Start,
                            "center" => FlexAlign::Center,
                            "end" => FlexAlign::End,
                            "stretch" => FlexAlign::Stretch,
                            a => {
                                return Err(rt(format!("ui.flex: align must be \"start\", \"center\", \"end\" or \"stretch\", got '{a}'")));
                            }
                        };
                    }
                    "justify" => {
                        layout.justify = match to_str(&value, &what)?.as_str() {
                            "start" => FlexJustify::Start,
                            "center" => FlexJustify::Center,
                            "end" => FlexJustify::End,
                            j => return Err(rt(format!("ui.flex: justify must be \"start\", \"center\" or \"end\", got '{j}'"))),
                        };
                    }
                    "wrap" => layout.wrap = to_bool(&value, &what)?,
                    "items" => items = value,
                    k => {
                        return Err(rt(format!(
                            "ui.flex: unknown option '{k}' (allowed: direction, gap, padding, align, justify, wrap, items)"
                        )));
                    }
                }
            }
            let items = match items {
                Value::Table(t) => t,
                Value::Nil => return Err(rt("ui.flex: options.items is required (the array of items to lay out)")),
                v => return Err(rt(format!("ui.flex: options.items must be an array of tables, got {}", v.type_name()))),
            };
            let count = items.raw_len();
            if count == 0 {
                return Err(rt("ui.flex: options.items is required and may not be empty"));
            }
            let mut spec = Vec::with_capacity(count);
            for (index, item) in items.sequence_values::<Value>().enumerate() {
                let index = index + 1;
                let item = match item? {
                    Value::Table(t) => t,
                    v => return Err(rt(format!("ui.flex: options.items[{index}] must be a table, got {}", v.type_name()))),
                };
                let what = format!("ui.flex: options.items[{index}]");
                let mut spec_item = FlexItem::default();
                // A "*" / "2*" basis is a grow weight. Keep it aside until every key was read, so an explicit
                // "grow" wins whatever order Lua iterates the table in.
                let mut star_grow: Option<f32> = None;
                let mut grow_set = false;
                for pair in item.pairs::<String, Value>() {
                    let (key, value) = pair?;
                    let field = format!("{what}.{key}");
                    match key.as_str() {
                        "basis" => match &value {
                            // A share ("*", "2*") grows from a basis of 0 with that weight, as in ui.split.
                            Value::String(s) => {
                                let t = s.to_string_lossy();
                                let share = t.strip_suffix('*').map(|n| if n.is_empty() { Ok(1.0) } else { n.parse::<f32>() });
                                match share {
                                    Some(Ok(weight)) if weight > 0.0 && weight.is_finite() => {
                                        spec_item.basis = 0.0;
                                        star_grow = Some(weight);
                                    }
                                    _ => return Err(rt(format!("{field}: a basis is a number or \"*\" / \"2*\", got \"{t}\""))),
                                }
                            }
                            v => spec_item.basis = non_negative(to_num(v, &field)?, &field)?,
                        },
                        "grow" => {
                            spec_item.grow = non_negative(to_num(&value, &field)?, &field)?;
                            grow_set = true;
                        }
                        "shrink" => spec_item.shrink = non_negative(to_num(&value, &field)?, &field)?,
                        "min_size" => spec_item.min = non_negative(to_num(&value, &field)?, &field)?,
                        "max_size" => spec_item.max = non_negative(to_num(&value, &field)?, &field)?,
                        "cross" => {
                            spec_item.cross = if value.is_nil() { None } else { Some(non_negative(to_num(&value, &field)?, &field)?) };
                        }
                        k => {
                            return Err(rt(format!("{what}: unknown key '{k}' (allowed: basis, grow, shrink, min_size, max_size, cross)")));
                        }
                    }
                }
                if !grow_set {
                    spec_item.grow = star_grow.unwrap_or(spec_item.grow);
                }
                spec.push(spec_item);
            }
            let cells = spark_core::ui::flex(Rect::new(x, y, width, height), &layout, &spec);
            let out = lua.create_table()?;
            for c in cells {
                let t = lua.create_table()?;
                t.set("x", c.x)?;
                t.set("y", c.y)?;
                t.set("w", c.w)?;
                t.set("h", c.h)?;
                out.push(t)?;
            }
            Ok(out)
        })?,
    )?;

    ui.set(
        "navigation",
        lua.create_function(|lua, on: Option<bool>| {
            with(lua, |w| {
                if let Some(on) = on {
                    w.ui.navigation = on;
                }
                Ok(w.ui.navigation)
            })
        })?,
    )?;

    ui.set(
        "focus",
        lua.create_function(|lua, id: Value| {
            let id = if id.is_nil() { None } else { Some(widget_id(&id, "ui.focus")?) };
            with(lua, |w| {
                w.ui.focus = id;
                Ok(())
            })
        })?,
    )?;

    ui.set(
        "focused",
        lua.create_function(|lua, id: Value| {
            let id = if id.is_nil() { None } else { Some(widget_id(&id, "ui.focused")?) };
            with(lua, |w| {
                Ok(match id {
                    Some(id) => w.ui.focus == Some(id),
                    None => w.ui.focus.is_some(),
                })
            })
        })?,
    )?;

    ui.set("hovered", lua.create_function(|lua, ()| with(lua, |w| Ok(w.ui.hovered())))?)?;

    ui.set(
        "describe",
        lua.create_function(|lua, (id, label): (Value, String)| {
            let id = widget_id(&id, "ui.describe")?;
            with(lua, |w| {
                w.ui.describe_widget(id, label);
                Ok(())
            })
        })?,
    )?;
    ui.set(
        "measure",
        lua.create_function(|lua, (text, ONum(size)): (String, ONum)| {
            with(lua, |w| {
                let size = w.ui.measure(&mut w.canvas, &text, size.unwrap_or(16.0));
                Ok((size.x, size.y))
            })
        })?,
    )?;
    let modal = lua.create_function(|lua, draw: Function| {
        with(lua, |w| {
            w.ui.begin_modal();
            Ok(())
        })?;
        let result = draw.call::<bool>(());
        with(lua, |w| {
            w.ui.end_modal(result.as_ref().is_ok_and(|closed| *closed));
            Ok(())
        })?;
        result
    })?;
    // Tabs, dropdown, modal, virtual list, table and tree are written in Luau on top of the widgets above.
    lua.load(include_str!("ui_widgets.luau")).set_name("=ui_widgets").call::<()>((&ui, modal))?;
    lua.load(include_str!("ui_view.luau")).set_name("=ui_view").call::<()>(&ui)?;
    // Text shared with widgets and forwarded to the system clipboard by the windowed runner.
    let clipboard = lua.create_table()?;
    clipboard.set("get", lua.create_function(|lua, ()| with(lua, |w| Ok(w.ui.clipboard.clone())))?)?;
    clipboard.set(
        "set",
        lua.create_function(|lua, text: String| {
            if text.len() > 1 << 20 {
                return Err(rt("clipboard.set: the text is larger than 1 MiB"));
            }
            with(lua, |w| {
                w.ui.set_clipboard(text);
                Ok(())
            })
        })?,
    )?;
    lua.globals().set("clipboard", clipboard)?;
    lua.globals().set("ui", ui)?;
    Ok(())
}
