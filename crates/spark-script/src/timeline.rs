//! Timed events and property animation for in-game sequences.

use mlua::Lua;

use crate::convert::LuaResult;

pub(crate) fn install(lua: &Lua) -> LuaResult<()> {
    lua.load(include_str!("timeline.luau")).set_name("=spark.timeline").exec()
}
