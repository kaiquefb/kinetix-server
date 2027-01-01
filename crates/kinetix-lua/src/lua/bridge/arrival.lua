-- Kinetix Server - Copyright (C) 2026 Lucas Giovanni
-- SPDX-License-Identifier: GPL-2.0-only

-- What `login.lua` of Canary does and the arrival of this server does not: it
-- starts the scripts that follow every player. The other half of that file is
-- in `data/scripts/players/arrival.lua`, or done by the engine.
local kinetix, parts = ...
local native = kinetix.native

-- Not here: DropLoot, as the engine takes what a dead player loses. Those that
-- need what does not exist yet are not started by `registerEvent`.
local FOLLOWERS = {
	"PlayerDeath", "BossParticipation",
}

local function arrive(player)
	player = parts.classes.old(player)
	for _, name in ipairs(FOLLOWERS) do
		player:registerEvent(name)
	end
	-- What weakens those who hit it is asked about here.
	native.heed(player, "hurt", true)
	parts.boards.arrive(player)
	parts.records.arrive(player)
	parts.hazard.arrive(player)
	parts.soulpit.arrive(player)
	player:sendBosstiaryCooldownTimer()
end

function parts.follow_arrivals()
	kinetix.listen("login", arrive)
end
