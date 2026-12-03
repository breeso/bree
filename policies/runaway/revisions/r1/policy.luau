--!strict
local Contract = require("../../contracts/v1/types")

return function(input: Contract.Input): Contract.Output
	if input.mode == "spin" then
		local n = 0
		while n >= 0 do
			n += 1
		end
	else
		local grown: { string } = {}
		local i = 0
		while i >= 0 do
			i += 1
			grown[i] = string.rep("x", 1024) .. tostring(i)
		end
	end
	return { done = true }
end
