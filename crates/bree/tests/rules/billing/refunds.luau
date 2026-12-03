--!strict
export type Line = { sku: string, cents: integer }
export type Input = { lines: { Line }, reason: "damaged" | "changed_mind", totals: { [string]: number } }
export type Output = { refund_cents: integer, restock: { { sku: string } } }

return function(input: Input): Output
	local total = 0
	local restock = {}
	for _, line in input.lines do
		total += line.cents
		if input.reason == "changed_mind" then
			table.insert(restock, { sku = line.sku })
		end
	end
	return { refund_cents = total, restock = restock }
end
