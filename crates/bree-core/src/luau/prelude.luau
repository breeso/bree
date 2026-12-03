-- Installed in every VM before the sandbox is sealed.
-- Errors Bree raises carry a marker so the engine can tell an `invalid()`
-- call from a bug: "\31bree\31<code>\31<field>\31<message>".

function invalid(field, message)
	error("\31bree\31invalid_input\31" .. tostring(field) .. "\31" .. tostring(message), 0)
end
