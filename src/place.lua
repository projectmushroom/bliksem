-- Run inside Hyprland before the window opens, with `mode`, `w` and `h` set on the line above.
-- A rule places a window from its first frame. Moving it afterwards would show it tiled first.
local ours = { class = "^bliksem$" }
local x, y = 0, 0
if mode == "drawer" then
  -- As near the pointer as fits clear of the bar: a click on the bolt opens it right underneath, wherever the bar is.
  local m, c = hl.get_monitor_at_cursor(), hl.get_cursor_pos()
  local r = m.reserved
  local function near(at, size, from, to)
    return math.floor(math.max(from, math.min(at - size / 2, to - size)))
  end
  x = near(c.x - m.x, w, r.left, m.width / m.scale - r.right)
  y = near(c.y - m.y, h, r.top, m.height / m.scale - r.bottom)
end
-- One rule per way of opening and at most one switched on: a rule declared again keeps what it had before.
hl.window_rule({ name = "bliksem-drawer", enabled = mode == "drawer", match = ours, float = true, size = { w, h }, move = { x, y } })
hl.window_rule({ name = "bliksem-workspace", enabled = mode == "workspace", match = ours, workspace = "empty" })
hl.window_rule({ name = "bliksem-fullscreen", enabled = mode == "fullscreen", match = ours, fullscreen = true })
