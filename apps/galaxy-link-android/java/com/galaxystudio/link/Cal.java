package com.galaxystudio.link;

import android.Manifest;
import android.content.ContentResolver;
import android.content.ContentUris;
import android.content.ContentValues;
import android.content.Context;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.net.Uri;
import android.provider.CalendarContract.Calendars;
import android.provider.CalendarContract.Events;
import android.provider.CalendarContract.Instances;
import android.provider.CalendarContract.Reminders;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.HashMap;
import java.util.Map;
import java.util.TimeZone;

/**
 * The phone's calendars (Samsung account = account_type com.osp.app.signin, Google, Exchange …)
 * through CalendarContract. Recurring events are expanded with Instances for −30…+365 days; an
 * instance of a recurring event has the id "<event id>:<begin ms>".
 */
final class Cal {
    private Cal() {}
    private static final long DAY = 86_400_000L;
    private static final int MAX_EVENTS = 4000;

    static boolean permitted(Context c) {
        return c.checkSelfPermission(Manifest.permission.READ_CALENDAR) == PackageManager.PERMISSION_GRANTED;
    }

    private static boolean canWrite(Context c) {
        return c.checkSelfPermission(Manifest.permission.WRITE_CALENDAR) == PackageManager.PERMISSION_GRANTED;
    }

    /** {calendars: [all], events: [instances of the calendars in ids]} */
    static String query(Context c, JSONArray ids) throws Exception {
        JSONObject out = new JSONObject();
        JSONArray cals = new JSONArray(), evs = new JSONArray();
        out.put("calendars", cals).put("events", evs);
        if (!permitted(c)) return out.toString();
        ContentResolver cr = c.getContentResolver();
        try (Cursor k = cr.query(Calendars.CONTENT_URI, new String[]{Calendars._ID, Calendars.CALENDAR_DISPLAY_NAME,
                Calendars.ACCOUNT_NAME, Calendars.ACCOUNT_TYPE, Calendars.CALENDAR_COLOR, Calendars.CALENDAR_ACCESS_LEVEL},
                Calendars.VISIBLE + "=1", null, null)) {
            while (k != null && k.moveToNext()) {
                cals.put(new JSONObject().put("id", String.valueOf(k.getLong(0))).put("name", str(k, 1))
                        .put("account", str(k, 2)).put("account_type", str(k, 3)).put("color", k.getInt(4) & 0xFFFFFFFFL)
                        .put("writable", k.getInt(5) >= Calendars.CAL_ACCESS_CONTRIBUTOR));
            }
        }
        if (ids == null || ids.length() == 0) return out.toString();
        StringBuilder in = new StringBuilder();
        for (int i = 0; i < ids.length(); i++) {
            long id = Long.parseLong(ids.getString(i)); // numeric ids only: no SQL injection
            in.append(i == 0 ? "" : ",").append(id);
        }
        long now = System.currentTimeMillis();
        Uri.Builder b = Instances.CONTENT_URI.buildUpon();
        ContentUris.appendId(b, now - 30 * DAY);
        ContentUris.appendId(b, now + 365 * DAY);
        Map<Long, JSONArray> reminders = new HashMap<>();
        try (Cursor k = cr.query(b.build(), new String[]{Instances.EVENT_ID, Instances.BEGIN, Instances.END, Instances.TITLE,
                        Instances.EVENT_LOCATION, Instances.DESCRIPTION, Instances.ALL_DAY, Instances.CALENDAR_ID, Instances.RRULE,
                        Instances.HAS_ALARM},
                Instances.CALENDAR_ID + " IN (" + in + ")", null, Instances.BEGIN + " ASC")) {
            while (k != null && k.moveToNext() && evs.length() < MAX_EVENTS) {
                long eid = k.getLong(0);
                String rrule = k.isNull(8) ? null : k.getString(8);
                JSONObject e = new JSONObject()
                        .put("id", rrule == null ? String.valueOf(eid) : eid + ":" + k.getLong(1))
                        .put("cal_id", String.valueOf(k.getLong(7))).put("title", str(k, 3))
                        .put("start_ms", k.getLong(1)).put("end_ms", k.getLong(2)).put("all_day", k.getInt(6) != 0)
                        .put("location", str(k, 4)).put("notes", str(k, 5));
                if (rrule != null) e.put("rrule", rrule);
                if (k.getInt(9) != 0) reminders.put(eid, null);
                e.put("_eid", eid);
                evs.put(e);
            }
        }
        if (!reminders.isEmpty()) {
            StringBuilder rin = new StringBuilder();
            for (Long id : reminders.keySet()) rin.append(rin.length() == 0 ? "" : ",").append(id);
            try (Cursor k = cr.query(Reminders.CONTENT_URI, new String[]{Reminders.EVENT_ID, Reminders.MINUTES},
                    Reminders.EVENT_ID + " IN (" + rin + ")", null, null)) {
                while (k != null && k.moveToNext()) {
                    JSONArray a = reminders.get(k.getLong(0));
                    if (a == null) { a = new JSONArray(); reminders.put(k.getLong(0), a); }
                    a.put(k.getInt(1));
                }
            }
        }
        for (int i = 0; i < evs.length(); i++) {
            JSONObject e = evs.getJSONObject(i);
            JSONArray r = reminders.get(e.getLong("_eid"));
            e.remove("_eid");
            e.put("reminders_min", r == null ? new JSONArray() : r);
        }
        return out.toString();
    }

    /** cal_create / cal_update / cal_delete from the laptop. Only writable calendars. */
    static String write(Context c, JSONObject a) throws Exception {
        JSONObject res = new JSONObject().put("ok", false);
        if (!canWrite(c)) return res.put("error", "Calendar permission not granted on the phone").toString();
        ContentResolver cr = c.getContentResolver();
        String op = a.optString("op");
        JSONObject ev = a.optJSONObject("event");
        String id = ev != null ? ev.optString("id", "") : a.optString("id", "");
        long eid = 0, instance = 0;
        if (!id.isEmpty()) {
            String[] p = id.split(":");
            eid = Long.parseLong(p[0]);
            if (p.length > 1) instance = Long.parseLong(p[1]);
        }
        String calId = ev != null ? ev.optString("cal_id") : calendarOf(cr, eid);
        if (calId == null || !writable(cr, calId)) return res.put("error", "That calendar is read-only").toString();

        switch (op) {
            case "create": {
                ContentValues v = values(ev, true);
                v.put(Events.CALENDAR_ID, Long.parseLong(calId));
                Uri u = cr.insert(Events.CONTENT_URI, v);
                if (u == null) return res.put("error", "Insert failed").toString();
                long nid = ContentUris.parseId(u);
                setReminders(cr, nid, ev.optJSONArray("reminders_min"));
                return res.put("ok", true).put("id", String.valueOf(nid)).toString();
            }
            case "update": {
                if (instance != 0) {
                    // One occurrence of a series: an exception event splits it off.
                    ContentValues v = values(ev, false);
                    v.put(Events.ORIGINAL_INSTANCE_TIME, instance);
                    Uri u = cr.insert(ContentUris.withAppendedId(Events.CONTENT_EXCEPTION_URI, eid), v);
                    return u == null ? res.put("error", "Update failed").toString()
                            : res.put("ok", true).put("id", ContentUris.parseId(u) + "").toString();
                }
                int n = cr.update(ContentUris.withAppendedId(Events.CONTENT_URI, eid), values(ev, true), null, null);
                setReminders(cr, eid, ev.optJSONArray("reminders_min"));
                return n > 0 ? res.put("ok", true).put("id", id).toString() : res.put("error", "Event not found").toString();
            }
            case "delete": {
                if (instance != 0) {
                    ContentValues v = new ContentValues();
                    v.put(Events.ORIGINAL_INSTANCE_TIME, instance);
                    v.put(Events.STATUS, Events.STATUS_CANCELED);
                    Uri u = cr.insert(ContentUris.withAppendedId(Events.CONTENT_EXCEPTION_URI, eid), v);
                    return u == null ? res.put("error", "Delete failed").toString() : res.put("ok", true).put("id", id).toString();
                }
                int n = cr.delete(ContentUris.withAppendedId(Events.CONTENT_URI, eid), null, null);
                return n > 0 ? res.put("ok", true).put("id", id).toString() : res.put("error", "Event not found").toString();
            }
            default:
                return res.put("error", "Unknown operation").toString();
        }
    }

    private static ContentValues values(JSONObject ev, boolean withRecurrence) {
        ContentValues v = new ContentValues();
        boolean allDay = ev.optBoolean("all_day");
        long start = ev.optLong("start_ms"), end = ev.optLong("end_ms");
        v.put(Events.TITLE, ev.optString("title"));
        v.put(Events.EVENT_LOCATION, ev.optString("location"));
        v.put(Events.DESCRIPTION, ev.optString("notes"));
        v.put(Events.ALL_DAY, allDay ? 1 : 0);
        v.put(Events.EVENT_TIMEZONE, allDay ? "UTC" : TimeZone.getDefault().getID());
        v.put(Events.DTSTART, start);
        String rrule = ev.isNull("rrule") ? "" : ev.optString("rrule", "");
        if (withRecurrence && !rrule.isEmpty()) {
            // Recurring events store a duration instead of an end time.
            v.put(Events.RRULE, rrule);
            v.put(Events.DURATION, "P" + Math.max(0, (end - start) / 1000) + "S");
            v.putNull(Events.DTEND);
        } else {
            v.put(Events.DTEND, end);
        }
        return v;
    }

    private static void setReminders(ContentResolver cr, long eid, JSONArray mins) throws Exception {
        if (mins == null) return;
        cr.delete(Reminders.CONTENT_URI, Reminders.EVENT_ID + "=?", new String[]{String.valueOf(eid)});
        for (int i = 0; i < mins.length(); i++) {
            ContentValues v = new ContentValues();
            v.put(Reminders.EVENT_ID, eid);
            v.put(Reminders.MINUTES, mins.getInt(i));
            v.put(Reminders.METHOD, Reminders.METHOD_ALERT);
            cr.insert(Reminders.CONTENT_URI, v);
        }
    }

    private static String calendarOf(ContentResolver cr, long eid) {
        try (Cursor k = cr.query(ContentUris.withAppendedId(Events.CONTENT_URI, eid), new String[]{Events.CALENDAR_ID}, null, null, null)) {
            return k != null && k.moveToFirst() ? String.valueOf(k.getLong(0)) : null;
        }
    }

    private static boolean writable(ContentResolver cr, String calId) {
        if (!Bridge.calIds.contains("\"" + calId + "\"")) return false; // only calendars the user chose to sync
        try (Cursor k = cr.query(ContentUris.withAppendedId(Calendars.CONTENT_URI, Long.parseLong(calId)),
                new String[]{Calendars.CALENDAR_ACCESS_LEVEL}, null, null, null)) {
            return k != null && k.moveToFirst() && k.getInt(0) >= Calendars.CAL_ACCESS_CONTRIBUTOR;
        }
    }

    private static String str(Cursor k, int i) { return k.isNull(i) ? "" : k.getString(i); }
}
