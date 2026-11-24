local function copy_timestamp(markdown)
    local path = mp.get_property("path")
    local time = mp.get_property_number("time-pos")
    if not path or path == "-" or path:match("^%a[%w+.-]*://") or not time or time < 0 then
        mp.osd_message("Open a local media file to copy a timestamp.")
        return
    end

    local args = {
        "rpin", "capture", mp.command_native({"normalize-path", path}),
        "--time", string.format("%.3f", time), "--copy",
    }
    if markdown then
        table.insert(args, "--markdown")
    end
    mp.command_native_async({
        name = "subprocess", args = args, playback_only = false,
        capture_stdout = true, capture_stderr = true,
    }, function(success, result)
        if not success or not result or result.status < 0 then
            mp.osd_message("Could not run rpin. Check that it is on PATH.", 6)
        elseif result.status == 0 then
            mp.osd_message("Copied timestamp link.")
        else
            local detail = result.stderr:match("^(.-)%s*$")
            mp.osd_message("Rootpin capture failed. " .. detail, 6)
        end
    end)
end

mp.add_key_binding("Ctrl+Shift+c", "copy-timestamp", function() copy_timestamp(false) end)
mp.add_key_binding("Ctrl+Shift+m", "copy-timestamp-markdown", function() copy_timestamp(true) end)
