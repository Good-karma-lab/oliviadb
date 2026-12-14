// SPDX-License-Identifier: Apache-2.0
// Release smoke (0.5.0, #114): typed sum, min and max in Java against the release image,
// including wide BigInteger sums, multi-page exact BigDecimals, empty listings (empty Optional,
// not zero), and a masked field returning 403.
import com.oliviadb.client.NativeClient;
import com.oliviadb.client.OliviaDbException;
import com.oliviadb.client.dsl.DecimalField;
import com.oliviadb.client.dsl.FieldType;
import com.oliviadb.gen.ledger.app.Item;
import com.oliviadb.gen.ledger.app.Ledger;
import com.oliviadb.gen.ledger.app.LedgerDb;
import java.math.BigDecimal;
import java.math.BigInteger;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.List;

public class AggregatesSmoke {
    record Row(int seq, int qty, BigDecimal amount, String label, BigDecimal secret) {}

    static void check(boolean cond, String what) {
        if (!cond) {
            System.out.println("FAIL java aggregates: " + what);
            System.exit(1);
        }
        System.out.println("ok   java aggregates: " + what);
    }

    public static void main(String[] args) throws Exception {
        var env = System.getenv();
        String id = env.get("SMOKE_ID") + "JV";
        String empty = id + "-E";

        boolean hasSecret = Arrays.stream(Item.Fields.class.getDeclaredMethods())
                .anyMatch(m -> m.getName().equals("secret"));
        check(!hasSecret, "masked field has no generated handle");

        List<Row> rows = List.of(
                new Row(1, 5, new BigDecimal("12.50"), "beta", new BigDecimal("99.00")),
                new Row(2, -3, new BigDecimal("-2.25"), "alpha", new BigDecimal("88.00")),
                new Row(3, 2_000_000_000, new BigDecimal("1000.00"), "delta", new BigDecimal("77.00")),
                new Row(4, 1_000_000_000, new BigDecimal("0.75"), "gamma", new BigDecimal("66.00")));
        BigInteger expectedQtySum = rows.stream()
                .map(r -> BigInteger.valueOf(r.qty()))
                .reduce(BigInteger.ZERO, BigInteger::add);
        int expectedQtyMin = rows.stream().mapToInt(Row::qty).min().orElseThrow();
        int expectedQtyMax = rows.stream().mapToInt(Row::qty).max().orElseThrow();
        BigDecimal expectedAmtSum = rows.stream()
                .map(Row::amount)
                .reduce(BigDecimal.ZERO, BigDecimal::add);
        BigDecimal expectedAmtMin = rows.stream().map(Row::amount).min(BigDecimal::compareTo).orElseThrow();
        BigDecimal expectedAmtMax = rows.stream().map(Row::amount).max(BigDecimal::compareTo).orElseThrow();
        String expectedLblMin = rows.stream().map(Row::label).min(String::compareTo).orElseThrow();
        String expectedLblMax = rows.stream().map(Row::label).max(String::compareTo).orElseThrow();

        var tls = new NativeClient.TlsOptions().caFile(Path.of(env.get("OLIVIADB_CA_FILE")));
        try (NativeClient nat = NativeClient.connectTls(
                env.get("OLIVIADB_NATIVE_HOST"),
                Integer.parseInt(env.get("OLIVIADB_NATIVE_PORT")),
                tls,
                "token",
                env.get("OLIVIADB_KEY"))) {
            var db = new LedgerDb(nat);
            db.insert(Ledger.all(), new Ledger.New(id, "Java ledger"));
            db.insert(Ledger.all(), new Ledger.New(empty, "Empty ledger"));
            var items = Ledger.key(id).items();
            var emptyItems = Ledger.key(empty).items();

            for (Row r : rows) {
                db.insert(items, new Item.New(r.seq(), r.qty(), r.amount(), r.label(), r.secret()));
            }

            check(db.list(items).sum(Item.Fields.qty()).orElseThrow().equals(expectedQtySum),
                    "sum(qty) == " + expectedQtySum);
            check(db.list(items).limit(1).sum(Item.Fields.qty()).orElseThrow().equals(expectedQtySum),
                    "multi-page sum(qty) exact");
            check(db.list(items).limit(1).min(Item.Fields.qty()).orElseThrow() == expectedQtyMin,
                    "min(qty) == " + expectedQtyMin);
            check(db.list(items).max(Item.Fields.qty()).orElseThrow() == expectedQtyMax,
                    "max(qty) == " + expectedQtyMax);

            check(db.list(items).sum(Item.Fields.amount()).orElseThrow().compareTo(expectedAmtSum) == 0,
                    "sum(amount) == " + expectedAmtSum);
            check(db.list(items).limit(1).sum(Item.Fields.amount()).orElseThrow().compareTo(expectedAmtSum) == 0,
                    "multi-page sum(amount) exact");
            check(db.list(items).min(Item.Fields.amount()).orElseThrow().compareTo(expectedAmtMin) == 0,
                    "min(amount) == " + expectedAmtMin);
            check(db.list(items).max(Item.Fields.amount()).orElseThrow().compareTo(expectedAmtMax) == 0,
                    "max(amount) == " + expectedAmtMax);

            check(db.list(items).min(Item.Fields.label()).orElseThrow().equals(expectedLblMin),
                    "min(label) == " + expectedLblMin);
            check(db.list(items).max(Item.Fields.label()).orElseThrow().equals(expectedLblMax),
                    "max(label) == " + expectedLblMax);

            check(db.list(emptyItems).sum(Item.Fields.amount()).isEmpty(), "empty sum(amount) is empty");
            check(db.list(emptyItems).min(Item.Fields.qty()).isEmpty(), "empty min(qty) is empty");

            // A hand-built handle for a masked field must be refused with 403.
            var secret = new DecimalField<Item>("secret", FieldType.decimal(18, 2));
            try {
                db.list(items).sum(secret);
                check(false, "masked field sum should throw 403");
            } catch (OliviaDbException e) {
                check(e.status() == 403, "masked field sum -> 403 (" + e.status() + ")");
            }
            try {
                db.list(items).min(secret);
                check(false, "masked field min should throw 403");
            } catch (OliviaDbException e) {
                check(e.status() == 403, "masked field min -> 403 (" + e.status() + ")");
            }
        }
        System.out.println("PASS java aggregates");
    }
}
