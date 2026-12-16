// SPDX-License-Identifier: Apache-2.0
// The JNI binding's replaceRecords and exportRecords (C ABI 20, oliviadb_replace_records and
// oliviadb_export_records): a database set to a given content in one call, read back in
// hierarchic sequence, validation only with checkOnly, and a bad input that leaves the old
// content. Prints "ok" or exits 1 with the first difference. usage: RecordsJ <store directory>
import com.oliviadb.dli.jni.Native;
import java.nio.charset.StandardCharsets;

public final class RecordsJ {
    static final String DBD = "         DBD   NAME=RECDB,ACCESS=(HIDAM,VSAM)\n"
            + "         SEGM  NAME=ROOT,PARENT=0,BYTES=10\n"
            + "         FIELD NAME=(RKEY,SEQ,U),BYTES=4,START=1,TYPE=C\n"
            + "         SEGM  NAME=CHILD,PARENT=ROOT,BYTES=6\n"
            + "         FIELD NAME=(CKEY,SEQ,U),BYTES=2,START=1,TYPE=C\n"
            + "         DBDGEN\n         FINISH\n         END\n";
    static final int ASCII_BE = 1;

    static byte[] b(String s) {
        return s.getBytes(StandardCharsets.ISO_8859_1);
    }

    static void check(boolean ok, String what) {
        if (!ok) {
            System.out.println("FAIL: " + what + " (" + Native.lastError() + ")");
            System.exit(1);
        }
    }

    static String show(Object[] a) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < a.length; i += 2) {
            sb.append(a[i]).append('=').append(new String((byte[]) a[i + 1], StandardCharsets.ISO_8859_1)).append(';');
        }
        return sb.toString();
    }

    public static void main(String[] args) {
        long sys = Native.open(args[0], 1);
        check(sys != 0, "open");
        check(Native.define(sys, DBD) == 0, "define");
        String[] names = {"ROOT", "CHILD", "CHILD", "ROOT"};
        byte[][] images = {b("K001first "), b("01aaaa"), b("02bbbb"), b("K002second")};
        
        check(Native.replaceRecords(sys, "RECDB", names, images, ASCII_BE, 1) == 4, "check only counts the segments");
        Object[] none = Native.exportRecords(sys, "RECDB");
        check(none != null && none.length == 0, "check only wrote nothing");
        check(Native.replaceRecords(sys, "RECDB", names, images, ASCII_BE, 0) == 4, "replace");
        Object[] got = Native.exportRecords(sys, "RECDB");
        String want = "ROOT=K001first ;CHILD=01aaaa;CHILD=02bbbb;ROOT=K002second;";
        check(got != null && show(got).equals(want), "export gives hierarchic sequence: " + (got == null ? null : show(got)));
        // A duplicate key is refused with the old content left.
        String[] dupNames = {"ROOT", "ROOT"};
        byte[][] dup = {b("K009x     "), b("K009y     ")};
        check(Native.replaceRecords(sys, "RECDB", dupNames, dup, ASCII_BE, 0) == -1, "a duplicate key is refused");
        check(show(Native.exportRecords(sys, "RECDB")).equals(want), "the old content is left");
        // The arrays must have the same length, and no element may be null.
        check(Native.replaceRecords(sys, "RECDB", names, new byte[][] {b("K001first ")}, ASCII_BE, 0) == -1, "lengths differ");
        check(Native.replaceRecords(sys, "RECDB", new String[] {"ROOT"}, new byte[][] {null}, ASCII_BE, 0) == -1, "a null image");
        check(Native.exportRecords(sys, "NOSUCHDB") == null, "an unknown database");
        // A replacement with no segments empties the database.
        check(Native.replaceRecords(sys, "RECDB", new String[0], new byte[0][], ASCII_BE, 0) == 0, "replace by nothing");
        check(Native.exportRecords(sys, "RECDB").length == 0, "empty");
        Native.close(sys);
        System.out.println("ok");
    }
}
