$PROBLEM Damage in one place leaves the rest readable
$INPUT ID TIME DV
$DATA data.csv IGNORE=#
$SUBROUTINES ADVAN1 TRANS2

$THETA (0, 2) (0, abc) (0, 4)
$THETA 5
$OMEGA 0.1 0.2

$PK
CL = THETA(1) * EXP(ETA(1))
V = THETA(2) * (1 +
K = CL/V

$ERROR
IF (DV.GT.0) THEN
  Y = F + EPS(1)
$SIGMA 1
