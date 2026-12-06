--!strict
-- Which queue handles a request. Its `rule` field holds a table, which
-- would be generated as a struct named Rule, beside the Rule marker type.

export type Input = {
	rule: {
		name: string,
		priority: int,
	},
}

export type Output = { queue: string }

return function(input: Input): Output
	if input.rule.priority > 5 then
		return { queue = "urgent" }
	end
	return { queue = "normal" }
end
