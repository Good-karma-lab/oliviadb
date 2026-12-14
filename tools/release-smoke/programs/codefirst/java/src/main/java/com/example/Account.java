// SPDX-License-Identifier: Apache-2.0
package com.example;

import com.oliviadb.client.schema.Child;
import com.oliviadb.client.schema.Field;
import com.oliviadb.client.schema.Key;

@Child(parent = Customer.class, unique = true)
public record Account(
        @Key(type = "string(20)") String number,
        @Field(number = 1, type = "string(3)") String currency,
        @Field(number = 2, type = "decimal(18,2)") String balance) {}
