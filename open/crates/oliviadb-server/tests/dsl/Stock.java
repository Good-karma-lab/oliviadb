// SPDX-License-Identifier: Apache-2.0
// Typed sum, min and max in the generated Java (spec/sdk-dsl.md 3): the field handles of
// `Shelf.Fields`, over HTTP and over the native protocol. The masked field has no handle. Expected
// values are worked out by hand from the writes.
import com.oliviadb.client.NativeClient;
import com.oliviadb.client.OliviaDbClient;
import com.oliviadb.client.dsl.Db;
import com.oliviadb.gen.stock.stk.Shelf;
import com.oliviadb.gen.stock.stk.StockDb;
import java.math.BigDecimal;
import java.math.BigInteger;
import java.net.URI;
import java.util.Optional;

public class Stock {
    static void eq(Object a, Object b, String what) {
        if (!java.util.Objects.equals(a, b)) {
            throw new AssertionError(what + ": " + a + " != " + b);
        }
    }

    static void run(Db db, String label) {
        eq(db.list(Shelf.all()).sum(Shelf.Fields.count()), Optional.of(BigInteger.valueOf(2_000_000_002L)), label + " sum of count");
        eq(db.list(Shelf.all()).sum(Shelf.Fields.price()), Optional.of(new BigDecimal("11.85")), label + " sum of price");
        eq(db.list(Shelf.all()).min(Shelf.Fields.count()), Optional.of(-3), label + " min of count");
        eq(db.list(Shelf.all()).max(Shelf.Fields.count()), Optional.of(2_000_000_000), label + " max of count");
        eq(db.list(Shelf.all()).min(Shelf.Fields.label()), Optional.of("x"), label + " min of label");
    }

    public static void main(String[] args) {
        String key = System.getenv("OLIVIADB_KEY");
        String[] hp = System.getenv("OLIVIADB_NATIVE_ADDR").split(":");
        var http = new StockDb(OliviaDbClient.builder(URI.create(System.getenv("OLIVIADB_URL"))).apiKey(key).build());
        try (NativeClient nat = NativeClient.connectTcp(hp[0], Integer.parseInt(hp[1]), "token", key)) {
            var rows = new StockDb(nat);
            eq(http.list(Shelf.all()).sum(Shelf.Fields.count()), Optional.empty(), "an empty listing has no sum");
            http.insert(Shelf.all(), Shelf.newNode("A").label("x").count(5).price(new BigDecimal("1.25")).secret(new BigDecimal("7.00")).build());
            http.insert(Shelf.all(), Shelf.newNode("B").label("x").count(-3).price(new BigDecimal("10.50")).secret(new BigDecimal("7.00")).build());
            http.insert(Shelf.all(), Shelf.newNode("C").label("x").count(2_000_000_000).price(new BigDecimal("0.10")).secret(new BigDecimal("7.00")).build());
            run(http, "http");
            run(rows, "native");
        }
        System.out.println("dsl stock: all tasks passed over HTTP and the native protocol");
    }
}
