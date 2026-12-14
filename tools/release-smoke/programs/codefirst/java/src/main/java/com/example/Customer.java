// SPDX-License-Identifier: Apache-2.0
package com.example;

import com.oliviadb.client.schema.Aggregate;
import com.oliviadb.client.schema.Field;
import com.oliviadb.client.schema.Index;
import com.oliviadb.client.schema.Key;
import java.time.LocalDate;

/** Code-first schema of the release smoke (docs/code-first.md, Java): emitted text equals model.olv. */
@Aggregate
@Index(name = "customer_by_name", fields = "name")
public record Customer(
        @Key(type = "string(12)") String id,
        @Field(number = 1, type = "string(80)", label = "Full name") String name,
        @Field(number = 2) LocalDate joined) {}
