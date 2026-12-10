#include <stddef.h>

typedef struct lua_State lua_State;

extern void lua_pushlstring(lua_State *L, const char *s, size_t len);
extern int lua_error(lua_State *L);
extern int lua_gettop(lua_State *L);
extern void lua_settop(lua_State *L, int idx);
extern void *lua_touserdata(lua_State *L, int idx);
extern void lua_pushlightuserdata(lua_State *L, void *p);
extern void lua_pushcclosure(lua_State *L, int (*fn)(lua_State *), int n);

#define HIKARI_LUA_REGISTRYINDEX (-10000)
#define HIKARI_LUA_UPVALUEINDEX(i) (-10002 - (i))

typedef struct HikariTrampolineResult {
    int nresults;
    int is_error;
    const char *err_ptr;
    size_t err_len;
    void (*err_drop)(const char *ptr, size_t len);
} HikariTrampolineResult;

typedef HikariTrampolineResult (*HikariRustCallback)(lua_State *L, void *ctx);

static int hikari_c_trampoline(lua_State *L)
{
    HikariRustCallback cb = (HikariRustCallback)lua_touserdata(L, HIKARI_LUA_UPVALUEINDEX(1));
    void *ctx = lua_touserdata(L, HIKARI_LUA_UPVALUEINDEX(2));
    HikariTrampolineResult res = cb(L, ctx);
    if (res.is_error) {
        if (res.err_ptr != NULL) {
            lua_pushlstring(L, res.err_ptr, res.err_len);
            if (res.err_drop != NULL) {
                res.err_drop(res.err_ptr, res.err_len);
            }
        } else {
            lua_pushlstring(L, "error", 5);
        }
        return lua_error(L);
    }
    return res.nresults;
}

void hikari_push_trampoline(lua_State *L, HikariRustCallback cb, void *ctx)
{
    lua_pushlightuserdata(L, (void *)cb);
    lua_pushlightuserdata(L, ctx);
    lua_pushcclosure(L, hikari_c_trampoline, 2);
}

static int hikari_c_error_fn(lua_State *L)
{
    lua_pushlstring(L, "direct C lua_error", 18);
    return lua_error(L);
}

void hikari_push_c_error_fn(lua_State *L)
{
    lua_pushcclosure(L, hikari_c_error_fn, 0);
}
