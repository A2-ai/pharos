$PROBLEM Two-compartment model with first-order absorption
$INPUT ID TIME DV AMT EVID MDV WT
$DATA ../data/pk.csv IGNORE=@
$SUBROUTINES ADVAN4 TRANS4

$PK
TVCL = THETA(1) * (WT/70)**0.75
CL   = TVCL * EXP(ETA(1))
V2   = THETA(2) * EXP(ETA(2))
Q    = THETA(3)
V3   = THETA(4)
KA   = THETA(5) * EXP(ETA(3))
S2   = V2

$ERROR
IPRED = F
W = SQRT(THETA(6)**2 + (THETA(7)*IPRED)**2)
IF (W.EQ.0) W = 1
Y = IPRED + W*EPS(1)

$THETA
(0, 5)        ; CL
(0, 50)       ; V2
(0, 10)       ; Q
(0, 100)      ; V3
(0, 1.2)      ; KA
(0, 0.1)      ; ADD
(0, 0.2)      ; PROP

$OMEGA BLOCK(2)
0.1
0.01 0.1
$OMEGA 0.3

$SIGMA 1 FIX

$ESTIMATION METHOD=1 INTERACTION MAXEVAL=9999
$TABLE ID TIME IPRED CWRES NOPRINT ONEHEADER FILE=sdtab1
