module Account
  owns Account
    id       Id
    balance  Money
    status   open | frozen
  uses Money
  port Ledger
    query find id
      returns Account or none
    command save account

query lookup id
  returns Account or none
  reads Ledger
  does
    Ledger.find id

query can_withdraw amount is Money, from: account
  returns Bool
  does
    account.status == open and amount > 0 and amount <= account.balance

command deposit amount is Money, to: account
  writes Ledger
  requires amount > 0
  requires account.status == open
  ensures  account.balance == before.balance + amount
  example
    given account.balance == 100
    deposit 50, to: account
    then account.balance == 150
  example frozen account
    given account.status == frozen
    deposit 50, to: account
    then rejected
  does
    Ledger.save account with balance: account.balance + amount

command withdraw amount is Money, from: account
  writes Ledger
  expects 2000 a day
  requires can_withdraw amount, from: account
  ensures  account.balance == before.balance - amount
  ensures  account.balance >= 0
  example
    given account.balance == 100
    withdraw 30, from: account
    then account.balance == 70
  example overdraft
    given account.balance == 100
    withdraw 500, from: account
    then rejected
  does
    Ledger.save account with balance: account.balance - amount
